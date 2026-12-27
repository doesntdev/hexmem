//! Logical, private workspace transfer. The live owner authenticates the exact exported
//! bytes and current withdrawal set. A snapshot alone never authorizes its own restore.
use crate::sql::{Connection, Value};
use crate::{
    Actor, Address, Config, Engine, Error, Ref, Result, Rights, evidence, lexical,
    store::{digest, one},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

// Fixed table and column allowlist, in FK insertion order. No filenames or SQL from input.
const TABLES: &[(&str, &str)] = &[
    ("heads", "id,revision,cool_at,expire_at"),
    (
        "revisions",
        "id,revision,statement,author,recorded_at,effective_from,basis",
    ),
    ("sources", "id,revision,origin,digest,body"),
    (
        "archive_blocks",
        "id,revision,compressed,original_bytes,checksum",
    ),
    ("evidence", "id,revision,relation,start_byte,end_byte"),
    ("aliases", "alias,id,revision"),
    ("passage_catalog", "id,revision,truncated"),
    (
        "edges",
        "subject,subject_rev,relation,object_id,object_rev,author,recorded_at",
    ),
    (
        "source_events",
        "id,actor,request_key,origin,body,digest,recorded_at,state,extractor,summarizer,proposals,summary",
    ),
    ("accepted", "event,slot,memory,fingerprint"),
    ("tombstones", "id,revision,withdrawn,retained"),
    ("withdrawn_keys", "kind,fingerprint"),
    ("grants", "principal,rights,generation"),
];
#[derive(Serialize, Deserialize, PartialEq)]
enum Cell {
    Number(i64),
    Text(String),
    Utf8Blob(String),
    Binary(Vec<u8>),
    Null,
}
impl Cell {
    fn from_sql(value: Value) -> Result<Self> {
        Ok(match value {
            Value::Null => Self::Null,
            Value::Integer(i) => Self::Number(i),
            Value::Text(s) => Self::Text(s),
            Value::Blob(bytes) => match String::from_utf8(bytes) {
                Ok(s) => Self::Utf8Blob(s),
                Err(error) => Self::Binary(error.into_bytes()),
            },
            _ => return Err(Error::Integrity),
        })
    }
    fn to_sql(&self) -> Value {
        match self {
            Self::Number(i) => Value::Integer(*i),
            Self::Text(s) => Value::Text(s.clone()),
            Self::Utf8Blob(s) => Value::Blob(s.as_bytes().into()),
            Self::Binary(v) => Value::Blob(v.clone()),
            Self::Null => Value::Null,
        }
    }
}
type Rows = Vec<Vec<Cell>>;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    version: u8,
    scope: String,
    tables: BTreeMap<String, Rows>,
}
async fn select(db: &Connection, scope: &str, table: &str, cols: &str) -> Result<Rows> {
    let columns = cols.split(',').count();
    let mut rows = db
        .query(
            format!("SELECT {cols} FROM {table} WHERE scope=? ORDER BY {cols}"),
            [scope],
        )
        .await?;
    let mut result = vec![];
    while let Some(row) = rows.next().await? {
        let values = (0..columns)
            .map(|i| Cell::from_sql(row.get_value(i)?))
            .collect::<Result<Vec<_>>>()?;
        result.push(values);
    }
    Ok(result)
}
async fn verify_sources(db: &Connection, scope: &str) -> Result<()> {
    for (table, revision) in [("sources", "revision"), ("source_events", "0")] {
        let mut rows = db
            .query(
                format!("SELECT digest,body,id,{revision} FROM {table} WHERE scope=?"),
                [scope],
            )
            .await?;
        while let Some(row) = rows.next().await? {
            let Value::Blob(body) = row.get_value(1)? else {
                return Err(Error::Integrity);
            };
            let body =
                crate::archive::decode(db, (scope, &row.get::<String>(2)?, row.get(3)?), body)
                    .await?;
            if digest(&body) != row.get::<String>(0)? {
                return Err(Error::Integrity);
            }
        }
    }
    for broken in [
        "SELECT 1 FROM heads h LEFT JOIN revisions r ON r.scope=h.scope AND r.id=h.id AND r.revision=h.revision WHERE h.scope=? AND r.id IS NULL LIMIT 1",
        "SELECT 1 FROM revisions r LEFT JOIN sources s ON s.scope=r.scope AND s.id=r.id AND s.revision=r.revision WHERE r.scope=? AND s.id IS NULL LIMIT 1",
        "SELECT 1 FROM revisions r LEFT JOIN heads h ON h.scope=r.scope AND h.id=r.id WHERE r.scope=? AND (h.id IS NULL OR h.revision<r.revision) LIMIT 1",
        "SELECT 1 FROM aliases a LEFT JOIN heads h ON h.scope=a.scope AND h.id=a.id AND h.revision=a.revision WHERE a.scope=? AND h.id IS NULL LIMIT 1",
        "SELECT 1 FROM heads h JOIN tombstones t ON t.id=h.id AND t.scope=h.scope WHERE h.scope=? LIMIT 1",
        "SELECT 1 FROM accepted a LEFT JOIN heads h ON h.scope=a.scope AND h.id=a.memory WHERE a.scope=? AND h.id IS NULL LIMIT 1",
    ] {
        if db.query(broken, [scope]).await?.next().await?.is_some() {
            return Err(Error::Integrity);
        }
    }
    let mut rows = db
        .query("SELECT id,revision FROM evidence WHERE scope=?", [scope])
        .await?;
    while let Some(row) = rows.next().await? {
        let r = Ref {
            address: Address {
                scope: scope.into(),
                id: row.get(0)?,
            },
            revision: row.get(1)?,
        };
        evidence::explain_pinned(db, &r).await?;
    }
    Ok(())
}

async fn rebuild(db: &Connection, scope: &str) -> Result<()> {
    // Imported names remain provenance, never a live login or ownership claim.
    for (table, field) in [
        ("revisions", "author"),
        ("source_events", "actor"),
        ("edges", "author"),
    ] {
        db.execute(
            format!("UPDATE {table} SET {field}='import:'||{field} WHERE scope=?"),
            [scope],
        )
        .await?;
    }
    let mut maximum = 0i64;
    for (table, field) in [
        ("revisions", "recorded_at"),
        ("source_events", "recorded_at"),
        ("edges", "recorded_at"),
        ("tombstones", "withdrawn"),
    ] {
        maximum = maximum.max(
            one(
                db,
                &format!("SELECT coalesce(max({field}),0) FROM {table} WHERE scope=?"),
                [scope],
            )
            .await?
            .get(0)?,
        );
    }
    db.execute(
        "UPDATE revision_clock SET tick=? WHERE singleton=1",
        [maximum],
    )
    .await?;
    db.execute(
        "INSERT INTO outbox(scope,id,revision) SELECT scope,id,revision FROM heads WHERE scope=?",
        [scope],
    )
    .await?;
    let mut rows=db.query("SELECT h.id,h.revision,r.statement FROM heads h JOIN revisions r ON r.id=h.id AND r.scope=h.scope AND r.revision=h.revision WHERE h.scope=?",[scope]).await?;
    while let Some(row) = rows.next().await? {
        let id = row.get::<String>(0)?;
        let rev = row.get::<i64>(1)?;
        let mut terms = lexical::terms(&row.get::<String>(2)?).collect::<BTreeSet<_>>();
        let mut aliases = db
            .query(
                "SELECT alias FROM aliases WHERE scope=? AND id=?",
                (scope, id.as_str()),
            )
            .await?;
        while let Some(alias) = aliases.next().await? {
            terms.extend(lexical::terms(&alias.get::<String>(0)?))
        }
        for word in terms {
            db.execute(
                "INSERT INTO terms(scope,term,id,revision) VALUES(?,?,?,?)",
                (scope, word, id.as_str(), rev),
            )
            .await?;
        }
    }
    db.execute("INSERT INTO projection_gaps(scope,id,revision) SELECT scope,id,revision FROM heads WHERE scope=?",[scope]).await?;
    crate::passages::rebuild(db, scope).await?;
    lexical::bump(db, scope).await
}

async fn populate(target: &Engine, s: &Snapshot) -> Result<()> {
    let db = target.connect().await?;
    let tx = db.transaction().await?;
    let scope = s.scope.as_str();
    for &(name, cols) in TABLES {
        if name == "grants" {
            continue;
        }
        let values = s.tables.get(name).ok_or(Error::Integrity)?;
        let n = cols.split(',').count();
        let markers = ",?".repeat(n);
        let sql = format!("INSERT INTO {name}(scope,{cols}) VALUES(?{markers})");
        for row in values {
            if row.len() != n {
                return Err(Error::Integrity);
            }
            let args = std::iter::once(Value::from(scope))
                .chain(row.iter().map(Cell::to_sql))
                .collect::<Vec<_>>();
            tx.execute(&sql, args).await?;
        }
        if &select(&tx, scope, name, cols).await? != values {
            return Err(Error::Integrity);
        }
    }
    verify_sources(&tx, scope).await?;
    rebuild(&tx, scope).await?;
    tx.commit().await.map_err(|_| Error::OutcomeUnknown)
}

impl Engine {
    pub async fn export_scope(&self, a: &Actor, scope: &str) -> Result<Vec<u8>> {
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        self.authorize(&db, a, scope, Rights::ADMIN).await?;
        verify_sources(&db, scope).await?;
        let mut tables = BTreeMap::new();
        for &(name, cols) in TABLES {
            tables.insert(name.into(), select(&db, scope, name, cols).await?);
        }
        let bytes = serde_json::to_vec(&Snapshot {
            version: 1,
            scope: scope.into(),
            tables,
        })
        .map_err(|_| Error::Integrity)?;
        db.execute(
            "INSERT INTO authorized_exports(scope,digest) VALUES(?,?) ON CONFLICT DO NOTHING",
            (scope, digest(&bytes)),
        )
        .await?;
        Ok(bytes)
    }

    /// Offline restore requires this original workspace as its current trusted ledger.
    /// Without it the supplied file must stay quarantined, not be activated on trust.
    pub async fn restore_scope(
        &self,
        a: &Actor,
        scope: &str,
        bytes: &[u8],
        dest: &Path,
    ) -> Result<()> {
        if dest.try_exists()? {
            return Err(Error::Conflict);
        }
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        self.authorize(&db, a, scope, Rights::ADMIN).await?;
        one(
            &db,
            "SELECT 1 FROM authorized_exports WHERE scope=? AND digest=?",
            (scope, digest(bytes)),
        )
        .await?;
        let s: Snapshot = serde_json::from_slice(bytes).map_err(|_| Error::Integrity)?;
        if s.version != 1 || s.scope != scope || s.tables.len() != TABLES.len() {
            return Err(Error::Integrity);
        }
        for &(name, cols) in TABLES
            .iter()
            .filter(|(name, _)| matches!(*name, "tombstones" | "withdrawn_keys"))
        {
            if s.tables.get(name) != Some(&select(&db, scope, name, cols).await?) {
                return Err(Error::Conflict);
            }
        }
        let parent = dest
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        if parent
            .canonicalize()?
            .starts_with(self.root.canonicalize()?)
        {
            return Err(Error::Invalid("restore outside the source directory"));
        }
        let stage = tempfile::Builder::new()
            .prefix(".hexmem-restore-")
            .tempdir_in(parent)?;
        let root = stage.path().join("private");
        {
            let target = Engine::open(Config::new(&root)).await?;
            populate(&target, &s).await?;
        }
        {
            let check = Engine::open(Config::new(&root)).await?;
            verify_sources(&check.connect().await?, scope).await?;
        }
        promote(&root, dest)
    }
}
#[cfg(target_os = "linux")]
fn promote(root: &Path, dest: &Path) -> Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    renameat_with(CWD, root, CWD, dest, RenameFlags::NOREPLACE).map_err(std::io::Error::from)?;
    Ok(())
}
#[cfg(not(target_os = "linux"))]
fn promote(_root: &Path, _dest: &Path) -> Result<()> {
    Err(Error::Invalid("atomic restore is supported on Linux only"))
}
