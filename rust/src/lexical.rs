use crate::history::LIVE;
use crate::sql::{Connection, Row};
use crate::{Actor, Address, Command, Engine, Error, Ref, Result, Rights};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Serialize)]
pub struct Page {
    pub hits: Vec<Ref>,
    pub semantic: crate::Coverage,
    pub partial: bool,
}

pub(crate) fn terms(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
}

pub(crate) fn validate(cmd: &Command) -> Result<()> {
    if cmd.aliases.len() > 32
        || cmd
            .aliases
            .iter()
            .any(|s| s.trim().is_empty() || s.len() > 256 || s.contains('\0'))
    {
        return Err(Error::Invalid("invalid aliases"));
    }
    Ok(())
}

pub(crate) async fn bump(db: &Connection, scope: &str) -> Result<()> {
    db.execute(
        "INSERT INTO scope_clock(scope,generation) VALUES(?,1)
        ON CONFLICT(scope) DO UPDATE SET generation=scope_clock.generation+1",
        [scope],
    )
    .await?;
    Ok(())
}

pub(crate) async fn index(db: &Connection, r: &Ref, cmd: &Command) -> Result<()> {
    let (scope, id, rev) = r.key();
    let aliases = cmd
        .aliases
        .iter()
        .map(|s| s.trim().to_lowercase())
        .collect::<BTreeSet<_>>();
    let mut words = terms(&cmd.statement).collect::<BTreeSet<_>>();
    db.execute("DELETE FROM terms WHERE scope=? AND id=?", (scope, id))
        .await?;
    db.execute("DELETE FROM aliases WHERE scope=? AND id=?", (scope, id))
        .await?;
    for alias in aliases {
        words.extend(terms(&alias));
        db.execute(
            "INSERT INTO aliases(scope,alias,id,revision) VALUES(?,?,?,?)",
            (scope, alias, id, rev),
        )
        .await?;
    }
    write_terms(db, scope, id, rev, words).await?;
    bump(db, scope).await
}

pub(crate) async fn write_terms(
    db: &Connection,
    scope: &str,
    id: &str,
    rev: i64,
    words: BTreeSet<String>,
) -> Result<()> {
    // Keep positional statements below SQLite's conservative bind count.
    let words = words.into_iter().collect::<Vec<_>>();
    for chunk in words.chunks(100) {
        let markers = std::iter::repeat_n("(?,?,?,?)", chunk.len())
            .collect::<Vec<_>>()
            .join(",");
        let args = chunk
            .iter()
            .flat_map(|w| {
                [
                    crate::sql::Value::from(scope),
                    w.as_str().into(),
                    id.into(),
                    rev.into(),
                ]
            })
            .collect::<Vec<_>>();
        db.execute(
            format!("INSERT INTO terms(scope,term,id,revision) VALUES {markers}"),
            args,
        )
        .await?;
    }
    Ok(())
}

impl Engine {
    pub async fn resolve_alias(&self, actor: &Actor, scopes: &[&str], alias: &str) -> Result<Ref> {
        if scopes.len() > 64 || alias.len() > 256 {
            return Err(Error::Invalid("too many scopes or alias too long"));
        }
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        let mut found = None;
        for &scope in scopes.iter().collect::<BTreeSet<_>>() {
            match self.authorize(&db, actor, scope, Rights::READ).await {
                Err(Error::NotFound) => continue,
                other => {
                    other?;
                }
            }
            let mut rows = db
                .query(
                    format!("SELECT a.id,a.revision FROM aliases AS a INDEXED BY sqlite_autoindex_aliases_1
                     CROSS JOIN heads AS h INDEXED BY sqlite_autoindex_heads_1
                       ON a.scope=h.scope AND a.id=h.id AND a.revision=h.revision
                     WHERE a.scope=? AND a.alias=? AND {LIVE} LIMIT 2"),
                    (scope, alias.trim().to_lowercase()),
                )
                .await?;
            while let Some(row) = rows.next().await? {
                if found.is_some() {
                    return Err(Error::Ambiguous);
                }
                found = Some(Ref {
                    address: Address {
                        scope: scope.into(),
                        id: row.get(0)?,
                    },
                    revision: row.get(1)?,
                });
            }
        }
        found.ok_or(Error::NotFound)
    }

    /// Score by distinct matched terms. Explicitly flag truncated posting lists or result sets.
    pub async fn search(&self, actor: &Actor, scope: &str, query: &str) -> Result<Page> {
        let words = query_terms(query)?;
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        self.authorize(&db, actor, scope, Rights::READ).await?;
        let (hits, partial) = lookup(&db, scope, &words).await?;
        Ok(Page {
            hits,
            partial,
            semantic: crate::vector::coverage(&db, scope).await?,
        })
    }
}

fn query_terms(query: &str) -> Result<BTreeSet<String>> {
    if query.len() > 4096 {
        return Err(Error::Invalid("query too long"));
    }
    let words = terms(query).collect::<BTreeSet<_>>();
    if words.is_empty() || words.len() > 32 {
        return Err(Error::Invalid("expected 1 to 32 distinct terms"));
    }
    Ok(words)
}

/// Only the lexical half of contextualize suppresses English question filler.
/// Keep short names, negation and all-filler queries; direct search is literal.
pub(crate) fn context_terms(query: &str) -> Result<BTreeSet<String>> {
    let mut words = query_terms(query)?;
    const FILLER: &[&str] = &[
        "a", "an", "and", "are", "at", "be", "by", "did", "do", "does", "for", "from", "has",
        "have", "how", "in", "is", "of", "on", "that", "the", "this", "to", "was", "were", "what",
        "when", "where", "which", "who", "why", "with",
    ];
    let informative = |word: &String| !FILLER.contains(&word.as_str());
    if words.len() > 2 && words.iter().any(informative) {
        words.retain(informative);
    }
    Ok(words)
}

/// Fetch one bounded, ordered index range per distinct term in one statement.
/// A single global LIMIT would let a common term starve every subsequent one.
/// The numeric tag identifies each branch independently of interleaving. Only
/// the fixed SQL template, numeric branch and limit are interpolated.
pub(crate) async fn each_posting(
    db: &Connection,
    scope: &str,
    words: &BTreeSet<String>,
    range: &str,
    limit: usize,
    mut visit: impl FnMut(&Row) -> Result<()>,
) -> Result<bool> {
    let sql = (0..words.len())
        .map(|i| format!("SELECT {i}, * FROM ({range} LIMIT {})", limit + 1))
        .collect::<Vec<_>>()
        .join(" UNION ALL ");
    let args = words
        .iter()
        .flat_map(|word| [scope, word.as_str()])
        .collect::<Vec<_>>();
    let mut rows = db.query(sql, args).await?;
    let mut counts = vec![0; words.len()];
    let mut partial = false;
    while let Some(row) = rows.next().await? {
        let ordinal = usize::try_from(row.get::<i64>(0)?).map_err(|_| Error::Integrity)?;
        let count = counts.get_mut(ordinal).ok_or(Error::Integrity)?;
        if *count == limit {
            partial = true;
        } else {
            *count += 1;
            visit(&row)?;
        }
    }
    Ok(partial)
}

/// Called under the engine gate, after authorization for this exact scope.
pub(crate) async fn lookup(
    db: &Connection,
    scope: &str,
    words: &BTreeSet<String>,
) -> Result<(Vec<Ref>, bool)> {
    let mut scores = BTreeMap::new();
    let range = format!(
        "SELECT t.id,t.revision,
             CASE WHEN h.cool_at IS NOT NULL AND h.cool_at<=unixepoch('now') THEN 1 ELSE 0 END
             FROM terms AS t INDEXED BY sqlite_autoindex_terms_1
             CROSS JOIN heads AS h INDEXED BY sqlite_autoindex_heads_1
               ON t.scope=h.scope AND t.id=h.id AND t.revision=h.revision
             WHERE t.scope=? AND t.term=? AND {LIVE} ORDER BY t.id"
    );
    let mut partial = each_posting(db, scope, words, &range, 256, |row| {
        let key = (row.get::<String>(1)?, row.get::<i64>(2)?);
        let weight = if row.get::<i64>(3)? == 1 { 1 } else { 2 };
        *scores.entry(key).or_insert(0usize) += weight;
        Ok(())
    })
    .await?;
    let mut ranked: Vec<_> = scores.into_iter().collect();
    ranked.sort_by_key(|(_, score)| std::cmp::Reverse(*score));
    partial |= ranked.len() > 32;
    let hits = ranked
        .into_iter()
        .take(32)
        .map(|((id, revision), _)| Ref {
            address: Address {
                scope: scope.to_owned(),
                id,
            },
            revision,
        })
        .collect();
    Ok((hits, partial))
}
