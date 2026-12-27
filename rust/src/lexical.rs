use crate::sql::Connection;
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
    bump(db, scope).await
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
                    "SELECT a.id,a.revision FROM aliases a JOIN live_heads h ON a.scope=h.scope AND a.id=h.id AND a.revision=h.revision WHERE a.scope=? AND a.alias=? LIMIT 2",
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
        if query.len() > 4096 {
            return Err(Error::Invalid("query too long"));
        }
        let words = terms(query).collect::<BTreeSet<_>>();
        if words.is_empty() || words.len() > 32 {
            return Err(Error::Invalid("expected 1 to 32 distinct terms"));
        }
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        self.authorize(&db, actor, scope, Rights::READ).await?;
        let mut scores = BTreeMap::new();
        let mut partial = false;
        for word in words {
            let mut rows = db
                .query(
                    "SELECT t.id,t.revision,h.cooling FROM terms t JOIN live_heads h ON t.scope=h.scope AND t.id=h.id AND t.revision=h.revision WHERE t.scope=? AND t.term=? ORDER BY t.id LIMIT 257",
                    (scope, word),
                )
                .await?;
            let mut count = 0;
            while let Some(row) = rows.next().await? {
                if count == 256 {
                    partial = true;
                    break;
                }
                let key = (row.get::<String>(0)?, row.get::<i64>(1)?);
                let weight = if row.get::<i64>(2)? == 1 { 1 } else { 2 };
                *scores.entry(key).or_insert(0usize) += weight;
                count += 1;
            }
        }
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
        Ok(Page {
            hits,
            partial,
            semantic: crate::vector::coverage(&db, scope).await?,
        })
    }
}
