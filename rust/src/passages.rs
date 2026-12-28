//! Discover text in an authorized decision source without asserting it is a motive.
use crate::{
    Address, Error, Ref, Result, Span, evidence,
    history::LIVE,
    lexical,
    sql::{Connection, Value},
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Serialize)]
pub struct Lead {
    pub text: String,
    pub origin: String,
    pub citation: Span,
}
const MAX_POSTINGS: usize = 8192;
const WINDOW: usize = 1024;

/// Break at line boundaries and short, non-overlapping UTF-8 ranges. Keep exact
/// offsets in the original text, not in its normalized search representation.
fn postings(source: &str) -> (Vec<(String, i64, i64)>, bool) {
    let mut entries = vec![];
    let mut offset = 0;
    let mut unique = BTreeSet::new();
    let mut partial = false;
    for line in source.split_inclusive('\n') {
        let clean = line.trim_end_matches(['\r', '\n']);
        let mut remaining = clean;
        while !remaining.is_empty() {
            let mut n = remaining.floor_char_boundary(WINDOW.min(remaining.len()));
            if n < remaining.len()
                && let Some(last) = remaining[..n].rfind(char::is_whitespace)
                && last > 0
            {
                n = last;
            }
            let start = offset + clean.len() - remaining.len();
            let text = &remaining[..n];
            remaining = &remaining[n..];
            if !unique.insert(text) {
                continue;
            }
            for term in lexical::terms(text).collect::<BTreeSet<_>>() {
                if entries.len() == MAX_POSTINGS {
                    return (entries, true);
                }
                if term.len() > 256 {
                    partial = true;
                    continue;
                }
                entries.push((term, start as i64, (start + n) as i64));
            }
        }
        offset += line.len();
    }
    (entries, partial)
}

pub(crate) async fn index(db: &Connection, r: &Ref, text: &str) -> Result<()> {
    let (scope, id, rev) = r.key();
    if db
        .query(
            "SELECT 1 FROM passage_catalog WHERE scope=? AND id=? AND revision=?",
            r.key(),
        )
        .await?
        .next()
        .await?
        .is_some()
    {
        return Ok(());
    }
    let (entries, truncated) = postings(text);
    db.execute(
        "INSERT INTO passage_catalog(scope,id,revision,truncated) VALUES(?,?,?,?)",
        (scope, id, rev, i64::from(truncated)),
    )
    .await?;
    write_terms(db, r, entries).await
}
async fn write_terms(db: &Connection, r: &Ref, entries: Vec<(String, i64, i64)>) -> Result<()> {
    let (scope, id, rev) = r.key();
    for batch in entries.chunks(64) {
        let rows = std::iter::repeat_n("(?,?,?,?,?,?)", batch.len())
            .collect::<Vec<_>>()
            .join(",");
        let values = batch
            .iter()
            .flat_map(|(term, start, end)| {
                [
                    Value::from(scope),
                    term.as_str().into(),
                    id.into(),
                    rev.into(),
                    (*start).into(),
                    (*end).into(),
                ]
            })
            .collect::<Vec<_>>();
        db.execute(format!("INSERT INTO passage_terms(scope,term,id,revision,first_byte,last_byte) VALUES {rows}"),values).await?;
    }
    Ok(())
}

pub(crate) async fn rebuild(db: &Connection, scope: &str) -> Result<()> {
    let mut rows=db.query("SELECT c.id,c.revision,s.body,s.digest FROM passage_catalog c JOIN sources s ON c.id=s.id AND c.revision=s.revision AND c.scope=s.scope WHERE c.scope=?",[scope]).await?;
    while let Some(row) = rows.next().await? {
        let r = Ref {
            address: Address {
                scope: scope.into(),
                id: row.get(0)?,
            },
            revision: row.get(1)?,
        };
        let Value::Blob(raw) = row.get_value(2)? else {
            return Err(Error::Integrity);
        };
        let bytes = crate::archive::decode(db, r.key(), raw).await?;
        if crate::store::digest(&bytes) != row.get::<String>(3)? {
            return Err(Error::Integrity);
        }
        let (entries, _) = postings(std::str::from_utf8(&bytes).map_err(|_| Error::Integrity)?);
        write_terms(db, &r, entries).await?;
    }
    Ok(())
}

pub(crate) async fn locate(
    db: &Connection,
    scope: &str,
    words: &BTreeSet<String>,
) -> Result<(Vec<Lead>, bool)> {
    let mut ranks = BTreeMap::new();
    let mut partial = db
        .query(
            format!(
                "SELECT 1 FROM passage_catalog AS c INDEXED BY partial_passage
                 CROSS JOIN heads AS h INDEXED BY sqlite_autoindex_heads_1
                   ON h.scope=c.scope AND h.id=c.id AND h.revision=c.revision
                 WHERE c.scope=? AND c.truncated=1 AND {LIVE} LIMIT 1"
            ),
            [scope],
        )
        .await?
        .next()
        .await?
        .is_some();
    // Only one revision per id is eligible, so including revision in the
    // ordering preserves byte order and matches the posting index exactly.
    let range = format!(
        "SELECT p.id,p.revision,p.first_byte,p.last_byte
             FROM passage_terms AS p INDEXED BY sqlite_autoindex_passage_terms_1
             CROSS JOIN heads AS h INDEXED BY sqlite_autoindex_heads_1
               ON h.scope=p.scope AND h.id=p.id AND h.revision=p.revision
             WHERE p.scope=? AND p.term=? AND {LIVE}
             ORDER BY p.id,p.revision,p.first_byte"
    );
    partial |= lexical::each_posting(db, scope, words, &range, 64, |row| {
        let key = (
            row.get::<String>(1)?,
            row.get::<i64>(2)?,
            row.get::<i64>(3)?,
            row.get::<i64>(4)?,
        );
        *ranks.entry(key).or_insert(0u32) += 1;
        Ok(())
    })
    .await?;
    let mut ranked: Vec<_> = ranks.into_iter().collect();
    ranked.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let mut leads = vec![];
    partial |= ranked.len() > 4;
    for ((id, revision, start, end), _) in ranked.into_iter().take(4) {
        let source = Ref {
            address: Address {
                scope: scope.into(),
                id,
            },
            revision,
        };
        let row = crate::store::one(
            db,
            "SELECT origin,digest,body FROM sources WHERE scope=? AND id=? AND revision=?",
            source.key(),
        )
        .await?;
        let bytes = usize::try_from(start).map_err(|_| Error::Integrity)?
            ..usize::try_from(end).map_err(|_| Error::Integrity)?;
        let citation = Span {
            source,
            digest: row.get(1)?,
            bytes,
        };
        let text = evidence::checked_excerpt(db, &citation, row.get_value(2)?).await?;
        leads.push(Lead {
            text,
            citation,
            origin: row.get(0)?,
        });
    }
    Ok((leads, partial))
}

pub(crate) async fn issued(db: &Connection, span: &Span) -> Result<bool> {
    let (scope, id, rev) = span.source.key();
    let start = i64::try_from(span.bytes.start).map_err(|_| Error::Integrity)?;
    let end = i64::try_from(span.bytes.end).map_err(|_| Error::Integrity)?;
    Ok(db.query("SELECT 1 FROM passage_terms INDEXED BY passage_address WHERE scope=? AND id=? AND revision=? AND first_byte=? AND last_byte=? LIMIT 1",(scope,id,rev,start,end)).await?.next().await?.is_some())
}
