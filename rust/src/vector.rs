//! A published vector has immutable bytes, a scoped manifest entry and a live head.
//! The embedded HNSW is only a candidate generator; it never grants access.
use crate::{
    Actor, Address, Claim, Embedding, Engine, Error, Outcome, Ref, Result, Rights, Space, history,
    store::digest,
};
use serde::Serialize;
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    time::Duration,
};
use turso::Connection;
use uuid::Uuid;
use vecstore::{Distance, store::hnsw_backend::HnswBackend};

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
    let Some(g) = generation(db, scope, "active").await? else {
        return Ok(Coverage::Unavailable);
    };
    let mut rows=db.query("SELECT 1 FROM live_heads h LEFT JOIN vector_records v ON v.scope=h.scope
        AND v.id=h.id AND v.revision=h.revision AND v.generation=? WHERE h.scope=? AND v.id IS NULL LIMIT 1",
        (g.id,scope)).await?;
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

/// Never publish a path until the file and its directory entry are durable.
pub(crate) async fn persist(
    db: &Connection,
    root: &Path,
    g: &Generation,
    r: &Ref,
    values: Vec<f32>,
) -> Result<()> {
    let (scope, id, rev) = r.key();
    if scope != g.scope || history::resolve(db, &r.address, crate::AsOf::Current).await? != *r {
        return Err(Error::Conflict);
    }
    let vector = g.space.normalize(values)?;
    let bytes: Vec<u8> = vector.into_iter().flat_map(f32::to_le_bytes).collect();
    let blob = Uuid::new_v4().to_string();
    let path = path_for(root, &blob)?;
    let mut file = File::create_new(&path)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    #[cfg(unix)]
    File::open(directory(root)?)?.sync_all()?;
    db.execute(
        "INSERT INTO vector_files(scope,id,blob_id) VALUES(?,?,?)",
        (scope, id, blob.as_str()),
    )
    .await?;
    db.execute("INSERT INTO vector_records(scope,generation,id,revision,blob_id,digest) VALUES(?,?,?,?,?,?)
        ON CONFLICT(scope,generation,id) DO UPDATE SET revision=excluded.revision,blob_id=excluded.blob_id,digest=excluded.digest",
        (scope,g.id.as_str(),id,rev,blob,digest(&bytes))).await?;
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
        let mut db = self.connect().await?;
        let tx = db.transaction().await?;
        self.transition_in(&tx, a, c, "done").await?;
        if g.scope != c.reference().address.scope
            || generation(&tx, &g.scope, "active").await?.as_ref() != Some(g)
        {
            return Err(Error::Conflict);
        }
        persist(&tx, &self.root, g, c.reference(), values).await?;
        tx.commit().await.map_err(|_| Error::OutcomeUnknown)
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
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        self.authorize(&db, a, scope, Rights::READ).await?;
        if generation(&db, scope, "active").await?.as_ref() != Some(&g) {
            return Err(Error::RefreshRequired);
        }
        let mut rows=db.query("SELECT v.id,v.revision,v.blob_id,v.digest FROM vector_records v JOIN live_heads h
            ON v.scope=h.scope AND v.id=h.id AND v.revision=h.revision WHERE v.scope=? AND v.generation=? ORDER BY v.id",
            (scope,g.id.as_str())).await?;
        let mut items = vec![];
        while let Some(row) = rows.next().await? {
            let r = Ref {
                address: Address {
                    scope: scope.into(),
                    id: row.get(0)?,
                },
                revision: row.get(1)?,
            };
            items.push((r, row.get::<String>(2)?, row.get::<String>(3)?));
        }
        drop(rows);
        let root = self.root.clone();
        let space = g.space.clone();
        let hits = tokio::task::spawn_blocking(move || nearest(&root, &space, items, query, limit))
            .await
            .map_err(|_| Error::Unavailable)??;
        Ok(SemanticPage {
            generation: g,
            hits,
            coverage: coverage(&db, scope).await?,
        })
    }
}

fn nearest(
    root: &Path,
    space: &Space,
    items: Vec<(Ref, String, String)>,
    query: Vec<f32>,
    limit: usize,
) -> Result<Vec<Hit>> {
    if items.is_empty() {
        return Ok(vec![]);
    }
    let mut index =
        HnswBackend::new(space.dimensions, Distance::Cosine).map_err(|_| Error::Unavailable)?;
    for (i, (_, blob, sum)) in items.iter().enumerate() {
        index
            .insert(i.to_string(), &read(root, blob, sum, space)?)
            .map_err(|_| Error::Unavailable)?;
    }
    let mut hits = vec![];
    for (key, distance) in index.search(&query, limit.min(items.len())) {
        let i = key.parse::<usize>().map_err(|_| Error::Integrity)?;
        let reference = items.get(i).ok_or(Error::Integrity)?.0.clone();
        if !distance.is_finite() {
            return Err(Error::Integrity);
        }
        hits.push(Hit {
            reference,
            score: (1. - distance).clamp(-1., 1.),
        });
    }
    hits.sort_by(|x, y| {
        y.score
            .total_cmp(&x.score)
            .then(x.reference.address.id.cmp(&y.reference.address.id))
    });
    Ok(hits)
}
