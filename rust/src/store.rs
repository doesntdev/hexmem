use crate::sql::{Connection, Database, IntoParams, Row};
use crate::{
    Actor, Address, AsOf, Command, Config, Error, Indexing, Receipt, Record, Ref, Result, Rights,
    history,
};
use sha2::{Digest, Sha256};
use std::fs::{self, File, TryLockError};
use tokio::sync::Mutex;
use uuid::Uuid;

const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/001_memory.sql"),
    include_str!("../migrations/002_evidence.sql"),
    include_str!("../migrations/003_grants.sql"),
    include_str!("../migrations/004_history.sql"),
    include_str!("../migrations/005_terms.sql"),
    include_str!("../migrations/006_relations.sql"),
    include_str!("../migrations/007_work_claims.sql"),
    include_str!("../migrations/008_spaces.sql"),
    include_str!("../migrations/009_proposals.sql"),
    include_str!("../migrations/009b_hooks.sql"),
    include_str!("../migrations/010_withdrawal.sql"),
    include_str!("../migrations/010b_forget_receipts.sql"),
    include_str!("../migrations/010c_exports.sql"),
    include_str!("../migrations/011_dependencies.sql"),
    include_str!("../migrations/012_archive.sql"),
    include_str!("../migrations/012b_segments.sql"),
    include_str!("../migrations/013_projection_gaps.sql"),
    include_str!("../migrations/014_passages.sql"),
    include_str!("../migrations/015_basis.sql"),
];

impl Ref {
    pub(crate) fn key(&self) -> (&str, &str, i64) {
        (&self.address.scope, &self.address.id, self.revision)
    }
}
pub(crate) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub(crate) async fn one(db: &Connection, sql: &str, args: impl IntoParams) -> Result<Row> {
    db.query(sql, args)
        .await?
        .next()
        .await?
        .ok_or(Error::NotFound)
}

/// The host owns this handle. All operations serialize through one local gate.
/// A connection belongs to a single operation; cancelled transactions are never reused.
pub struct Engine {
    db: Box<dyn Database>,
    pub(crate) index: std::sync::Arc<dyn crate::IndexFactory>,
    pub(crate) hot: crate::cache::Hot,
    pub(crate) segments: crate::segments::Pool,
    pub(crate) reasons: crate::reason_index::Reasons,
    pub(crate) reads: crate::cache::Counters,
    pub(crate) root: std::path::PathBuf,
    pub(crate) session: Uuid,
    pub(crate) gate: Mutex<()>,
    pub(crate) cursors: crate::context::Cursors,
    // Release the file lock only after dropping the database.
    _lock: File,
    pub(crate) events: tokio::sync::watch::Sender<()>,
    pub(crate) progress: tokio::sync::watch::Sender<()>,
}

fn directory(config: &Config) -> Result<File> {
    let root = &config.root;
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(root)?;
    let meta = fs::symlink_metadata(root)?;
    if !meta.is_dir() {
        return Err(Error::Invalid("private directory required"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err(Error::Invalid("directory must be private (0700)"));
        }
    }
    for name in ["owner.lock", "hexmem.db", "hexmem.db-wal", "hexmem.db-shm"] {
        match fs::symlink_metadata(root.join(name)) {
            Ok(metadata) if !metadata.is_file() => {
                return Err(Error::Invalid("unexpected storage path"));
            }
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => (),
        }
    }
    let lock = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(root.join("owner.lock"))?;
    lock.try_lock().map_err(|e| match e {
        TryLockError::WouldBlock => Error::Busy,
        TryLockError::Error(e) => e.into(),
    })?;
    Ok(lock)
}

async fn migrate(db: Connection) -> Result<()> {
    let tx = db.transaction().await?;
    tx.execute(
        "CREATE TABLE IF NOT EXISTS migrations(version INTEGER PRIMARY KEY,digest TEXT NOT NULL)",
        (),
    )
    .await?;
    let mut applied = 0;
    {
        let mut rows = tx
            .query("SELECT version,digest FROM migrations ORDER BY version", ())
            .await?;
        while let Some(row) = rows.next().await? {
            let sql = MIGRATIONS.get(applied).ok_or(Error::Migration)?;
            if row.get::<i64>(0)? != (applied + 1) as i64
                || row.get::<String>(1)? != digest(sql.as_bytes())
            {
                return Err(Error::Migration);
            }
            applied += 1;
        }
    }
    for (i, &sql) in MIGRATIONS.iter().enumerate().skip(applied) {
        tx.execute_batch(sql).await?;
        tx.execute(
            "INSERT INTO migrations(version,digest) VALUES(?,?)",
            ((i + 1) as i64, digest(sql.as_bytes())),
        )
        .await?;
    }
    tx.commit().await.map_err(|_| Error::OutcomeUnknown)
}

impl Engine {
    pub async fn open(config: Config) -> Result<Self> {
        let lock = directory(&config)?;
        let path = config.root.join("hexmem.db");
        let db = config.sql.open(&path).await?;
        let engine = Self {
            db,
            root: config.root,
            index: config.index,
            reads: Default::default(),
            hot: Default::default(),
            segments: Default::default(),
            reasons: Default::default(),
            session: Uuid::new_v4(),
            gate: Mutex::new(()),
            cursors: Default::default(),
            _lock: lock,
            events: tokio::sync::watch::channel(()).0,
            progress: tokio::sync::watch::channel(()).0,
        };
        let connection = engine.connect().await?;
        migrate(connection).await?;
        Ok(engine)
    }
    pub(crate) async fn connect(&self) -> Result<Connection> {
        self.reads
            .opens
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let db = Connection(self.db.connect()?);
        db.execute("PRAGMA foreign_keys=ON", ()).await?;
        Ok(db)
    }
    pub async fn recall(&self, actor: &Actor, address: &Address, when: AsOf) -> Result<Record> {
        let _guard = self.gate.lock().await;
        if matches!(when, AsOf::Current)
            && let Some(record) = self.cached(actor, address)?
        {
            return Ok(record);
        }
        let db = self.connect().await?;
        self.authorize(&db, actor, &address.scope, Rights::READ)
            .await?;
        let r = history::resolve(&db, address, when).await?;
        let record = history::record(&db, &r).await?;
        if matches!(when, AsOf::Current) {
            let expiry = one(
                &db,
                "SELECT expire_at FROM heads WHERE scope=? AND id=?",
                (address.scope.as_str(), address.id.as_str()),
            )
            .await?
            .get::<Option<i64>>(0)?;
            self.warm(actor, &record, expiry)?;
        }
        Ok(record)
    }
    pub async fn remember(&self, actor: &Actor, cmd: Command) -> Result<Receipt> {
        self.write(actor, None, &cmd, crate::Basis::Asserted).await
    }
    pub async fn revise(&self, actor: &Actor, expected: &Ref, cmd: Command) -> Result<Receipt> {
        self.write(actor, Some(expected), &cmd, crate::Basis::Asserted)
            .await
    }

    /// Only the trusted host can label a verbatim observed record. This does not
    /// by itself verify any claim. A separate explicit link is required.
    pub async fn observe(&self, actor: &Actor, cmd: Command) -> Result<Receipt> {
        if cmd.source != cmd.statement || cmd.rationale.is_some() {
            return Err(Error::Invalid(
                "observations require the exact source statement, without a rationale",
            ));
        }
        self.write(actor, None, &cmd, crate::Basis::Observed).await
    }
    async fn write(
        &self,
        actor: &Actor,
        expected: Option<&Ref>,
        cmd: &Command,
        basis: crate::Basis,
    ) -> Result<Receipt> {
        cmd.validate()?;
        if expected.is_some_and(|r| r.address.scope != cmd.scope) {
            return Err(Error::NotFound);
        }
        let encoded =
            serde_json::to_vec(&(expected, cmd)).map_err(|_| Error::Invalid("command encoding"))?;
        let fingerprint = if basis == crate::Basis::Observed {
            digest(&[b"observed:".as_slice(), &encoded].concat())
        } else {
            digest(&encoded)
        };
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        let tx = db.transaction().await?;
        self.authorize(
            &tx,
            actor,
            &cmd.scope,
            if basis == crate::Basis::Observed {
                Rights::ADMIN
            } else {
                Rights::WRITE
            },
        )
        .await?;
        self.invalidate(&cmd.scope);
        let result = append(&tx, actor, expected, cmd, &fingerprint, basis).await;
        match result {
            Ok(reference) => {
                crate::passages::index(&tx, &reference, &cmd.source).await?;
                tx.commit().await.map_err(|_| Error::OutcomeUnknown)?;
                self.events.send_replace(());
                self.progress.send_replace(());
                Ok(Receipt {
                    reference,
                    key: cmd.key.clone(),
                    indexing: Indexing::Pending,
                })
            }
            Err(error) => {
                tx.rollback().await?;
                Err(error)
            }
        }
    }
}

pub(crate) async fn append(
    db: &Connection,
    actor: &Actor,
    expected: Option<&Ref>,
    cmd: &Command,
    fingerprint: &str,
    basis: crate::Basis,
) -> Result<Ref> {
    let scope = cmd.scope.as_str();
    crate::lexical::validate(cmd)?;
    crate::lifecycle::check_key(db, scope, "memory", &actor.name, &cmd.key).await?;
    // Replay precedes the head check: a committed edit may already have a successor.
    {
        let mut rows = db
            .query(
                "SELECT payload_digest, id, revision
            FROM receipts
            WHERE actor=? AND scope=? AND request_key=?",
                (actor.name.as_str(), scope, cmd.key.as_str()),
            )
            .await?;
        if let Some(row) = rows.next().await? {
            if row.get::<String>(0)? != fingerprint {
                return Err(Error::Conflict);
            }
            return Ok(Ref {
                address: Address {
                    scope: cmd.scope.clone(),
                    id: row.get(1)?,
                },
                revision: row.get(2)?,
            });
        }
    }
    let recorded = history::tick(db).await?;
    let effective = cmd.effective_from.unwrap_or(recorded);
    if effective > recorded {
        return Err(Error::Invalid("future effective time"));
    }
    let reference = match expected {
        None => {
            let id = Uuid::new_v4().to_string();
            db.execute(
                "INSERT INTO heads(scope,id,revision) VALUES(?,?,1)",
                (scope, id.as_str()),
            )
            .await?;
            Ref {
                address: Address {
                    scope: scope.to_owned(),
                    id,
                },
                revision: 1,
            }
        }
        Some(prev) => {
            let revision = prev.revision.checked_add(1).ok_or(Error::Conflict)?;
            if db
                .execute(
                    "UPDATE heads SET revision=revision+1 WHERE scope=? AND id=? AND revision=?",
                    prev.key(),
                )
                .await?
                != 1
            {
                return Err(Error::Conflict);
            }
            Ref {
                address: prev.address.clone(),
                revision,
            }
        }
    };
    if let Some(prev) = expected {
        db.execute("UPDATE outbox SET state='superseded',claim_id=NULL WHERE scope=? AND id=? AND revision=?",prev.key()).await?;
    }
    crate::lexical::index(db, &reference, cmd).await?;
    crate::vector::missing(db, &reference).await?;
    let (_, id, rev) = reference.key();
    db.execute(
        "INSERT INTO revisions(scope, id, revision, statement, author, recorded_at, effective_from,basis)
            VALUES(?,?,?,?,?,?,?,?)",
        (
            scope,
            id,
            rev,
            cmd.statement.as_str(),
            actor.name.as_str(),
            recorded,
            effective,
            basis.label(),
        ),
    )
    .await?;
    let body = cmd.source.as_bytes();
    let encoded = crate::archive::encode(db, reference.key(), body).await?;
    db.execute(
        "INSERT INTO sources(scope,id,revision,origin,digest,body) VALUES(?,?,?,?,?,?)",
        (scope, id, rev, cmd.origin.as_str(), digest(body), encoded),
    )
    .await?;
    if let Some(range) = &cmd.rationale {
        db.execute(
            "INSERT INTO evidence(scope, id, revision, relation, start_byte, end_byte)
            VALUES(?,?,?,'motivated_by',?,?)",
            (scope, id, rev, range.start as i64, range.end as i64),
        )
        .await?;
    }
    db.execute(
        "INSERT INTO receipts(actor, scope, request_key, payload_digest, id, revision)
            VALUES(?,?,?,?,?,?)",
        (
            actor.name.as_str(),
            scope,
            cmd.key.as_str(),
            fingerprint,
            id,
            rev,
        ),
    )
    .await?;
    db.execute(
        "INSERT INTO outbox(scope,id,revision) VALUES(?,?,?)",
        reference.key(),
    )
    .await?;
    Ok(reference)
}
