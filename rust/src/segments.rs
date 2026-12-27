//! Bounded vector working set. SQL selects a generation and current revision keys;
//! the adapter sees numeric slots and normalized vectors, never scopes or source text.
use crate::sql::Connection;
use crate::{
    Actor, Address, Coverage, Engine, Error, Generation, Hit, Ref, Result, Rights, SemanticPage,
    vector,
};
use crate::{CandidateIndex, IndexFactory};
use std::{
    collections::VecDeque,
    path::Path,
    sync::{Arc, Mutex, atomic::Ordering},
};

const ROWS: usize = 128;
const WINDOWS: usize = 4;
const RESIDENT: usize = 4;

/// Deterministic angular sketch. It routes, never determines the final rank.
pub(crate) fn bucket(values: &[f32]) -> i64 {
    let mut sums = [0f64; 8];
    for (i, &v) in values.iter().enumerate() {
        let bits = (i as u64 + 1)
            .wrapping_mul(0x9e3779b97f4a7c15)
            .rotate_right(23);
        for (j, sum) in sums.iter_mut().enumerate() {
            *sum += if bits & (1 << j) == 0 {
                v as f64
            } else {
                -(v as f64)
            };
        }
    }
    sums.into_iter().fold(0, |n, v| n * 2 + i64::from(v > 0.))
}

#[derive(Clone, PartialEq, Eq)]
struct Entry {
    reference: Ref,
    blob: String,
    digest: String,
    sealed: bool,
}
#[derive(Clone, PartialEq, Eq)]
struct Manifest {
    entries: Vec<Entry>,
    limited: bool,
}
async fn members(db: &Connection, g: &Generation, query: &[f32]) -> Result<Manifest> {
    let mut entries = Vec::new();
    let cap = ROWS * WINDOWS;
    // Probe only a bounded number of indexed keys to choose the small-corpus path.
    let large = db
        .query(
            "SELECT 1 FROM vector_records WHERE scope=? AND generation=? LIMIT 1 OFFSET ?",
            (g.scope.as_str(), g.id.as_str(), cap as i64),
        )
        .await?
        .next()
        .await?
        .is_some();
    let code = bucket(query);
    let probes: Vec<Option<i64>> = if large {
        std::iter::once(Some(code))
            .chain((0..8).map(|i| Some(code ^ (1 << i))))
            .collect()
    } else {
        vec![None]
    };
    for probe in probes {
        let bound = (cap - entries.len()) as i64;
        if bound == 0 {
            break;
        }
        let sql="SELECT v.id,v.revision,v.blob_id,v.digest,v.sealed FROM vector_records v JOIN live_heads h
            ON v.scope=h.scope AND v.id=h.id AND v.revision=h.revision WHERE v.scope=? AND v.generation=?";
        let mut rows = if let Some(key) = probe {
            db.query(
                format!("{sql} AND v.bucket=? ORDER BY v.sealed,v.id LIMIT ?"),
                (g.scope.as_str(), g.id.as_str(), key, bound),
            )
            .await?
        } else {
            db.query(
                format!("{sql} ORDER BY v.sealed,v.bucket,v.id LIMIT ?"),
                (g.scope.as_str(), g.id.as_str(), bound),
            )
            .await?
        };
        while let Some(row) = rows.next().await? {
            let reference = Ref {
                address: Address {
                    scope: g.scope.clone(),
                    id: row.get(0)?,
                },
                revision: row.get(1)?,
            };
            entries.push(Entry {
                reference,
                blob: row.get(2)?,
                digest: row.get(3)?,
                sealed: row.get::<i64>(4)? != 0,
            });
        }
    }
    entries.sort_by_key(|e| e.sealed);
    Ok(Manifest {
        entries,
        limited: large,
    })
}

struct Loaded {
    generation: String,
    items: Vec<Entry>,
    index: Box<dyn CandidateIndex>,
}
impl Loaded {
    fn build(
        factory: &dyn IndexFactory,
        g: &Generation,
        root: &Path,
        items: &[Entry],
    ) -> Result<Self> {
        let vectors = items
            .iter()
            .map(|item| vector::read(root, &item.blob, &item.digest, &g.space))
            .collect::<Result<Vec<_>>>()?;
        Ok(Self {
            generation: g.id.clone(),
            items: items.to_vec(),
            index: factory.build(vectors)?,
        })
    }
    fn candidates(&self, query: &[f32], limit: usize, out: &mut Vec<Hit>) -> Result<()> {
        let bound = limit.min(self.items.len());
        let results = self.index.search(query, bound)?;
        if results.len() > bound {
            return Err(Error::Integrity);
        }
        let mut seen = [false; ROWS];
        for (i, score) in results {
            let reference = self.items.get(i).ok_or(Error::Integrity)?.reference.clone();
            if !(-1.0..=1.0).contains(&score) || std::mem::replace(&mut seen[i], true) {
                return Err(Error::Integrity);
            }
            out.push(Hit { reference, score });
        }
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct Pool {
    active: Mutex<VecDeque<Arc<Loaded>>>,
    // Bound concurrent detached CPU work as well as cached partitions.
    runner: tokio::sync::Mutex<()>,
}
impl Pool {
    pub(crate) fn reset(&self) {
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear()
    }
    fn plan(&self, g: &Generation, m: &Manifest) -> Result<Vec<Window>> {
        let active = self.active.lock().map_err(|_| Error::Integrity)?;
        Ok(m.entries
            .chunk_by(|a, b| a.sealed == b.sealed)
            .flat_map(|group| group.chunks(ROWS))
            .map(|entries| {
                match active
                    .iter()
                    .find(|seg| seg.generation == g.id && seg.items == entries)
                {
                    Some(seg) => Window::Ready(Arc::clone(seg)),
                    None => Window::Cold(entries.to_vec()),
                }
            })
            .collect())
    }
    fn retain(&self, loaded: Vec<Arc<Loaded>>) -> Result<()> {
        let mut active = self.active.lock().map_err(|_| Error::Integrity)?;
        for seg in loaded {
            if active.len() >= RESIDENT {
                active.pop_front();
            }
            active.push_back(seg);
        }
        Ok(())
    }
}
enum Window {
    Ready(Arc<Loaded>),
    Cold(Vec<Entry>),
}

impl Engine {
    pub(crate) async fn search_partitions(
        &self,
        a: &Actor,
        g: Generation,
        query: Vec<f32>,
        limit: usize,
    ) -> Result<SemanticPage> {
        let _worker = self.segments.runner.lock().await;
        let (manifest, policy, windows) = {
            let _guard = self.gate.lock().await;
            let db = self.connect().await?;
            let policy = self.authorize(&db, a, &g.scope, Rights::READ).await?;
            if vector::generation(&db, &g.scope, "active").await?.as_ref() != Some(&g) {
                return Err(Error::RefreshRequired);
            }
            let m = members(&db, &g, &query).await?;
            let windows = self.segments.plan(&g, &m)?;
            (m, policy, windows)
        };
        let root = self.root.clone();
        let build_gen = g.clone();
        let factory = Arc::clone(&self.index);
        let q = query.clone();
        let result = tokio::task::spawn_blocking(move || -> Result<_> {
            let mut hits = vec![];
            let mut loaded = vec![];
            for window in windows {
                match window {
                    Window::Ready(segment) => segment.candidates(&q, limit, &mut hits)?,
                    Window::Cold(entries) => {
                        let seg = Arc::new(Loaded::build(
                            factory.as_ref(),
                            &build_gen,
                            &root,
                            &entries,
                        )?);
                        seg.candidates(&q, limit, &mut hits)?;
                        loaded.push(seg);
                    }
                }
            }
            hits.sort_by(|x, y| {
                y.score
                    .total_cmp(&x.score)
                    .then(x.reference.address.id.cmp(&y.reference.address.id))
            });
            hits.truncate(limit);
            Ok((hits, loaded))
        })
        .await
        .map_err(|_| Error::Unavailable)?;
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        if self.authorize(&db, a, &g.scope, Rights::READ).await? != policy
            || vector::generation(&db, &g.scope, "active").await?.as_ref() != Some(&g)
            || members(&db, &g, &query).await? != manifest
        {
            return Err(Error::RefreshRequired);
        }
        let (hits, loaded) = match result {
            Ok(result) => result,
            Err(err) => {
                // A faulty candidate adapter is not evidence of lost files. Confirm each
                // damaged blob against the still-current manifest before scheduling repair.
                let tx = db.transaction().await?;
                let mut changed = false;
                for entry in &manifest.entries {
                    if vector::read(&self.root, &entry.blob, &entry.digest, &g.space).is_ok() {
                        continue;
                    }
                    tx.execute(
                        "DELETE FROM vector_records WHERE scope=? AND generation=? AND blob_id=?",
                        (g.scope.as_str(), g.id.as_str(), entry.blob.as_str()),
                    )
                    .await?;
                    vector::missing(&tx, &entry.reference).await?;
                    changed = true;
                }
                tx.commit().await.map_err(|_| Error::OutcomeUnknown)?;
                if changed {
                    self.segments.reset();
                    self.events.send_replace(());
                }
                return Err(err);
            }
        };
        self.reads
            .segments
            .fetch_add(loaded.len() as u64, Ordering::Relaxed);
        self.segments.retain(loaded)?;
        let coverage = if manifest.limited {
            Coverage::Partial
        } else {
            vector::coverage(&db, &g.scope).await?
        };
        Ok(SemanticPage {
            generation: g,
            hits,
            coverage,
        })
    }
}
