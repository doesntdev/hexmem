//! A published vector has immutable bytes, a scoped manifest entry and a live head.
//! The candidate index never grants access.
use crate::history::LIVE;
use crate::sql::Connection;
use crate::{
    Actor, Claim, Embedding, Engine, Error, Outcome, Ref, Result, Rights, Space, history,
    store::digest,
};
use serde::Serialize;
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Eq, PartialEq)]
pub struct Generation {
    pub scope: String,
    pub id: String,
    pub space: Space,
}
#[derive(Debug, Serialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Coverage {
    Unavailable,
    Partial,
    Ready,
}
#[derive(Debug, Default, Serialize)]
pub struct IndexProgress {
    pub indexed: usize,
    pub failed: usize,
}
#[derive(Debug, Serialize)]
pub struct Hit {
    pub reference: Ref,
    pub score: f32,
}
#[derive(Debug, Serialize)]
pub struct SemanticPage {
    pub generation: Generation,
    pub hits: Vec<Hit>,
    pub coverage: Coverage,
}

pub(crate) async fn generation(
    db: &Connection,
    scope: &str,
    state: &str,
) -> Result<Option<Generation>> {
    let Some(row) = db
        .query(
            "SELECT generation,spec FROM spaces WHERE scope=? AND status=?",
            (scope, state),
        )
        .await?
        .next()
        .await?
    else {
        return Ok(None);
    };
    let space: Space =
        serde_json::from_str(&row.get::<String>(1)?).map_err(|_| Error::Integrity)?;
    space.spec()?;
    Ok(Some(Generation {
        scope: scope.into(),
        id: row.get(0)?,
        space,
    }))
}
pub(crate) async fn coverage(db: &Connection, scope: &str) -> Result<Coverage> {
    if generation(db, scope, "active").await?.is_none() {
        return Ok(Coverage::Unavailable);
    }
    let mut rows = db
        .query(
            format!(
                "SELECT 1 FROM projection_gaps AS p INDEXED BY sqlite_autoindex_projection_gaps_1
                     CROSS JOIN heads AS h INDEXED BY sqlite_autoindex_heads_1
                       ON p.scope=h.scope AND p.id=h.id AND p.revision=h.revision
                     WHERE p.scope=? AND {LIVE} LIMIT 1"
            ),
            [scope],
        )
        .await?;
    Ok(if rows.next().await?.is_some() {
        Coverage::Partial
    } else {
        Coverage::Ready
    })
}

fn directory(root: &Path) -> Result<PathBuf> {
    let path = root.join("vectors");
    match fs::create_dir(&path) {
        Ok(()) => (),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
        Err(e) => return Err(e.into()),
    }
    if !fs::symlink_metadata(&path)?.is_dir() {
        return Err(Error::Integrity);
    }
    Ok(path)
}
pub(crate) fn path_for(root: &Path, id: &str) -> Result<PathBuf> {
    let uuid = Uuid::parse_str(id).map_err(|_| Error::Integrity)?;
    Ok(directory(root)?.join(format!("{uuid}.f32")))
}

/// Persist ownership *before* writing bytes. Even cancelled or failed publication
/// must leave an addressable file for withdrawal. Call outside the SQL transaction
/// while holding the directory's write gate.
pub(crate) struct Prepared {
    blob: String,
    checksum: String,
    bucket: i64,
}
pub(crate) async fn prepare(
    db: &Connection,
    root: &Path,
    g: &Generation,
    r: &Ref,
    values: Vec<f32>,
) -> Result<Prepared> {
    let (scope, id, _) = r.key();
    if scope != g.scope || history::resolve(db, &r.address, crate::AsOf::Current).await? != *r {
        return Err(Error::Conflict);
    }
    let vector = g.space.normalize(values)?;
    let bucket = crate::segments::bucket(&vector);
    let bytes: Vec<u8> = vector.into_iter().flat_map(f32::to_le_bytes).collect();
    let blob = Uuid::new_v4().to_string();
    let path = path_for(root, &blob)?;
    db.execute(
        "INSERT INTO vector_files(scope,id,blob_id) VALUES(?,?,?)",
        (scope, id, blob.as_str()),
    )
    .await?;
    let mut file = File::create_new(&path)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    #[cfg(unix)]
    File::open(directory(root)?)?.sync_all()?;
    Ok(Prepared {
        blob,
        checksum: digest(&bytes),
        bucket,
    })
}

pub(crate) async fn publish(
    db: &Connection,
    g: &Generation,
    r: &Ref,
    prepared: Prepared,
) -> Result<()> {
    let (scope, id, rev) = r.key();
    db.execute("INSERT INTO vector_records(scope,generation,id,revision,blob_id,digest,bucket) VALUES(?,?,?,?,?,?,?)
        ON CONFLICT(scope,generation,id) DO UPDATE SET revision=excluded.revision,blob_id=excluded.blob_id,digest=excluded.digest,bucket=excluded.bucket,sealed=0",
        (scope,g.id.as_str(),id,rev,prepared.blob,prepared.checksum,prepared.bucket)).await?;
    Ok(())
}

pub(crate) fn read(root: &Path, blob: &str, expected: &str, space: &Space) -> Result<Vec<f32>> {
    let path = path_for(root, blob)?;
    let meta = fs::symlink_metadata(&path).map_err(|_| Error::Unavailable)?;
    if !meta.is_file() || meta.len() != space.dimensions as u64 * 4 {
        return Err(Error::Integrity);
    }
    let bytes = fs::read(path)?;
    if digest(&bytes) != expected {
        return Err(Error::Integrity);
    }
    let values = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .map(f32::from_le_bytes)
        .collect();
    space.normalize(values)
}

impl Engine {
    pub async fn enable_vectors(
        &self,
        a: &Actor,
        scope: &str,
        space: &Space,
    ) -> Result<Generation> {
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        self.authorize(&db, a, scope, Rights::ADMIN).await?;
        if let Some(g) = generation(&db, scope, "active").await? {
            return if g.space == *space {
                Ok(g)
            } else {
                Err(Error::Conflict)
            };
        }
        let g = Generation {
            scope: scope.into(),
            id: Uuid::new_v4().to_string(),
            space: space.clone(),
        };
        db.execute(
            "INSERT INTO spaces(scope,generation,spec,status) VALUES(?,?,?,'active')",
            (scope, g.id.as_str(), space.spec()?),
        )
        .await?;
        self.events.send_replace(());
        Ok(g)
    }
    pub async fn publish_embedding(
        &self,
        a: &Actor,
        c: &Claim,
        g: &Generation,
        values: Vec<f32>,
    ) -> Result<()> {
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        self.check_claim(&db, a, c).await?;
        if g.scope != c.reference().address.scope
            || generation(&db, &g.scope, "active").await?.as_ref() != Some(g)
        {
            return Err(Error::Conflict);
        }
        let prepared = prepare(&db, &self.root, g, c.reference(), values).await?;
        let tx = db.transaction().await?;
        self.transition_in(&tx, a, c, "done").await?;
        publish(&tx, g, c.reference(), prepared).await?;
        tx.execute(
            "DELETE FROM projection_gaps WHERE scope=? AND id=? AND revision=?",
            c.reference().key(),
        )
        .await?;
        // This changes membership without changing the decision revision.
        // Fence already running scorers even if the commit reply is lost.
        self.segments.changed(c.reference());
        tx.commit().await.map_err(|_| Error::OutcomeUnknown)?;
        self.progress.send_replace(());
        Ok(())
    }
    pub async fn index_pending(
        &self,
        a: &Actor,
        scope: &str,
        model: &dyn Embedding,
        limit: usize,
    ) -> Result<IndexProgress> {
        if !(1..=128).contains(&limit) {
            return Err(Error::Invalid("invalid batch limit"));
        }
        let g = self.enable_vectors(a, scope, &model.space()).await?;
        let mut report = IndexProgress::default();
        for _ in 0..limit {
            let Some(c) = self.claim(a, scope, Duration::from_secs(60)).await? else {
                return Ok(report);
            };
            let record = self
                .recall(a, &c.reference().address, crate::AsOf::Current)
                .await?;
            if record.reference != *c.reference() {
                continue;
            }
            let vector = model
                .embed(&record.statement)
                .and_then(|v| g.space.normalize(v));
            match vector {
                Ok(v) => {
                    self.publish_embedding(a, &c, &g, v).await?;
                    report.indexed += 1;
                }
                Err(_) => {
                    self.finish(a, &c, Outcome::Failed).await?;
                    report.failed += 1;
                }
            }
        }
        self.events.send_replace(());
        Ok(report)
    }
    pub async fn semantic_search(
        &self,
        a: &Actor,
        scope: &str,
        model: &dyn Embedding,
        text: &str,
        limit: usize,
    ) -> Result<SemanticPage> {
        if !(1..=128).contains(&limit) || text.len() > 4096 {
            return Err(Error::Invalid("invalid search bounds"));
        }
        let g = {
            let _guard = self.gate.lock().await;
            let db = self.connect().await?;
            self.authorize(&db, a, scope, Rights::READ).await?;
            generation(&db, scope, "active")
                .await?
                .ok_or(Error::Unavailable)?
        };
        if g.space != model.space() {
            return Err(Error::Unavailable);
        }
        let query = g.space.normalize(model.embed(text)?)?;
        self.search_partitions(a, g, query, limit).await
    }
}

/// Preserve uncertain and dead-letter statuses; only reopen a completed projection.
pub(crate) async fn missing(db: &Connection, r: &Ref) -> Result<()> {
    db.execute(
        "INSERT INTO projection_gaps(scope,id,revision) VALUES(?,?,?)
        ON CONFLICT(scope,id) DO UPDATE SET revision=excluded.revision",
        r.key(),
    )
    .await?;
    db.execute(
        "UPDATE outbox SET state='pending',claim_id=NULL,lease_until=NULL,holder=NULL
        WHERE scope=? AND id=? AND revision=? AND state='done'",
        r.key(),
    )
    .await?;
    Ok(())
}
