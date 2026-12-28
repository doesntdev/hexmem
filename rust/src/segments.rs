//! Keyset pages bound memory, not recall. Each window sees only normalized
//! vectors and numeric slots. Candidate adapters never decide eligibility.
mod pool;
pub(crate) use pool::Pool;

use crate::sql::{Connection, Value};
use crate::{
    Actor, Address, CandidateIndex, Coverage, Engine, Error, Generation, Hit, IndexFactory, Ref,
    Result, Rights, SemanticPage, history, vector,
};
use std::{
    collections::BTreeSet,
    path::Path,
    sync::{Arc, atomic::Ordering},
};

const ROWS: usize = 128;
const MAX_PAGE_ROWS: usize = 16_384;
const PAGE_BYTES: usize = 16 * 1024 * 1024;

/// Retain the on-disk angular sketch for readers of the projection format.
/// It must never decide which vectors are eligible for scoring.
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

#[derive(Clone)]
struct Entry {
    reference: Ref,
    blob: String,
    digest: String,
    sealed: bool,
}
struct Manifest {
    entries: Vec<Entry>,
    after: Option<String>,
    expires: Option<i64>,
}

fn capacity(g: &Generation) -> usize {
    MAX_PAGE_ROWS.min(PAGE_BYTES / (g.space.dimensions * size_of::<f32>()))
}

enum Selection<'a> {
    After(&'a str),
    Changed(&'a BTreeSet<String>),
}

/// Read one page by primary key, or recheck a bounded set of changed ids.
/// A single time bound across pages avoids a moving cutoff. Check it again
/// at delivery: an expiry needs no transaction to change membership.
async fn members(
    db: &Connection,
    g: &Generation,
    selection: Selection<'_>,
    at: i64,
) -> Result<Manifest> {
    let capacity = capacity(g);
    let mut args = Vec::<Value>::new();
    let (cte, sources, predicate) = match selection {
        Selection::After(_) => (String::new(), "", "v.id>?"),
        Selection::Changed(ids) => {
            let slots = std::iter::repeat_n("(?)", ids.len())
                .collect::<Vec<_>>()
                .join(",");
            args.extend(ids.iter().map(|id| Value::from(id.as_str())));
            (
                format!("WITH changed(id) AS (VALUES {slots})"),
                "changed AS c CROSS JOIN",
                "v.id=c.id",
            )
        }
    };
    args.push(g.scope.as_str().into());
    args.push(g.id.as_str().into());
    if let Selection::After(id) = selection {
        args.push(id.into());
    }
    args.push(at.into());
    args.push(((capacity + 1) as i64).into());
    let mut rows = db
        .query(
            format!(
                "{cte} SELECT v.id,v.revision,v.blob_id,v.digest,v.sealed,h.expire_at
         FROM {sources} vector_records AS v INDEXED BY sqlite_autoindex_vector_records_1
         CROSS JOIN heads AS h INDEXED BY sqlite_autoindex_heads_1
           ON h.scope=v.scope AND h.id=v.id AND h.revision=v.revision
         WHERE v.scope=? AND v.generation=? AND {predicate}
           AND (h.expire_at IS NULL OR h.expire_at>?)
         ORDER BY v.id LIMIT ?"
            ),
            args,
        )
        .await?;
    let mut entries: Vec<Entry> = Vec::new();
    let mut next = None;
    let mut expires = None;
    while let Some(row) = rows.next().await? {
        if entries.len() == capacity {
            next = entries.last().map(|e| e.reference.address.id.clone());
            break;
        }
        if let Some(end) = row.get::<Option<i64>>(5)? {
            expires = Some(end.min(expires.unwrap_or(end)));
        }
        entries.push(Entry {
            reference: Ref {
                address: Address {
                    scope: g.scope.clone(),
                    id: row.get(0)?,
                },
                revision: row.get(1)?,
            },
            blob: row.get(2)?,
            digest: row.get(3)?,
            sealed: row.get::<i64>(4)? != 0,
        });
    }
    Ok(Manifest {
        entries,
        after: next,
        expires,
    })
}

struct Window {
    items: Vec<Entry>,
    index: Box<dyn CandidateIndex>,
}
struct Loaded {
    windows: Vec<Arc<Window>>,
    after: Option<String>,
    expires: Option<i64>,
    len: usize,
    built: usize,
}

struct Reuse {
    page: Arc<Loaded>,
    changed: BTreeSet<String>,
}

// Never patch a prefix with a continuation: adding or removing a row can
// change the page boundary. The caller has re-read all changed ids, so an
// absent replacement means an expired, superseded or not-yet-indexed row.
impl Reuse {
    fn merge(self, m: &mut Manifest) -> Vec<Arc<Window>> {
        let mut retained = Vec::with_capacity(self.page.windows.len());
        if let Some(end) = self.page.expires {
            m.expires = Some(end.min(m.expires.unwrap_or(end)));
        }
        for window in &self.page.windows {
            let current = |entry: &Entry| !self.changed.contains(&entry.reference.address.id);
            if window.items.len() == ROWS && window.items.iter().all(current) {
                retained.push(window.clone());
            } else {
                // Repack partial tails too, so repeated edits cannot fragment
                // an index into one tiny window per newly published row.
                m.entries
                    .extend(window.items.iter().filter(|e| current(e)).cloned());
            }
        }
        retained
    }
}

// Only a failed read can trigger file repair, never a faulty adapter.
struct Failure {
    error: Error,
    damaged: Option<Box<Entry>>,
}
impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self {
            error,
            damaged: None,
        }
    }
}

impl Loaded {
    fn build(
        factory: &dyn IndexFactory,
        g: &Generation,
        root: &Path,
        mut manifest: Manifest,
        reuse: Option<Reuse>,
    ) -> std::result::Result<Self, Failure> {
        let mut windows = reuse
            .map(|prior| prior.merge(&mut manifest))
            .unwrap_or_default();
        let kept = windows.len();
        let len = kept * ROWS + manifest.entries.len();
        if len > capacity(g) {
            return Err(Error::Integrity.into());
        }
        // The keyset cursor is already fixed. Keep ids ordered within each
        // layer so a tie at the local limit agrees with the global tie break.
        manifest.entries.sort_unstable_by(|a, b| {
            a.sealed
                .cmp(&b.sealed)
                .then_with(|| a.reference.address.id.cmp(&b.reference.address.id))
        });
        let mut entries = manifest.entries.into_iter();
        while let Some(first) = entries.as_slice().first() {
            let width = entries.as_slice()[..ROWS.min(entries.len())]
                .partition_point(|e| e.sealed == first.sealed);
            let mut vectors = Vec::with_capacity(width);
            let mut items = Vec::with_capacity(width);
            for item in entries.by_ref().take(width) {
                match vector::read(root, &item.blob, &item.digest, &g.space) {
                    Ok(row) => vectors.push(row),
                    Err(error) => {
                        return Err(Failure {
                            error,
                            damaged: Some(Box::new(item)),
                        });
                    }
                }
                items.push(item);
            }
            windows.push(Arc::new(Window {
                items,
                index: factory.build(vectors)?,
            }));
        }
        Ok(Self {
            built: windows.len() - kept,
            windows,
            after: manifest.after,
            expires: manifest.expires,
            len,
        })
    }

    fn candidates(&self, query: &[f32], limit: usize) -> Result<(Vec<Hit>, bool)> {
        let mut ranked = Vec::with_capacity(self.windows.len() * limit);
        let mut partial = false;
        for window in &self.windows {
            let items = &window.items;
            let bound = limit.min(items.len());
            let results = window.index.search(query, bound)?;
            if results.len() > bound {
                return Err(Error::Integrity);
            }
            partial |= results.len() < bound;
            let mut seen = [false; ROWS];
            for (slot, score) in results {
                let entry = items.get(slot).ok_or(Error::Integrity)?;
                if !(-1.0..=1.0).contains(&score) || std::mem::replace(&mut seen[slot], true) {
                    return Err(Error::Integrity);
                }
                ranked.push((&entry.reference, score));
            }
        }
        let compare = |a: &(&Ref, f32), b: &(&Ref, f32)| {
            b.1.total_cmp(&a.1)
                .then_with(|| a.0.address.id.cmp(&b.0.address.id))
        };
        if ranked.len() > limit {
            ranked.select_nth_unstable_by(limit, compare);
            ranked.truncate(limit);
        }
        let hits = ranked
            .into_iter()
            .map(|(r, score)| Hit {
                reference: r.clone(),
                score,
            })
            .collect();
        Ok((hits, partial))
    }
}

enum Page {
    Warm(Arc<Loaded>),
    Cold(Manifest, Option<Reuse>),
}

struct Scored {
    block: Arc<Loaded>,
    hits: Vec<Hit>,
    partial: bool,
}

impl Page {
    fn score(
        self,
        factory: &dyn IndexFactory,
        g: &Generation,
        root: &Path,
        query: &[f32],
        limit: usize,
    ) -> std::result::Result<Scored, Failure> {
        let block = match self {
            Self::Warm(block) => block,
            Self::Cold(m, prior) => Arc::new(Loaded::build(factory, g, root, m, prior)?),
        };
        let (hits, partial) = block.candidates(query, limit)?;
        Ok(Scored {
            block,
            hits,
            partial,
        })
    }
}

/// Check just the returned keys in addition to the complete snapshot fence.
/// The generation and revision must agree in both the manifest and live heads.
async fn eligible(db: &Connection, g: &Generation, hits: &[Hit]) -> Result<bool> {
    if hits.is_empty() {
        return Ok(true);
    }
    let slots = std::iter::repeat_n("(?,?)", hits.len())
        .collect::<Vec<_>>()
        .join(",");
    let mut args = Vec::with_capacity(hits.len() * 2 + 2);
    for hit in hits {
        args.push(Value::from(hit.reference.address.id.as_str()));
        args.push(hit.reference.revision.into());
    }
    args.push(g.scope.as_str().into());
    args.push(g.id.as_str().into());
    let live = history::LIVE;
    let row = crate::store::one(
        db,
        &format!(
            "WITH wanted(id,rev) AS (VALUES {slots})
         SELECT count(*) FROM wanted AS w
         CROSS JOIN vector_records AS v INDEXED BY sqlite_autoindex_vector_records_1
           ON v.id=w.id AND v.revision=w.rev
         CROSS JOIN heads AS h INDEXED BY sqlite_autoindex_heads_1
           ON h.scope=v.scope AND h.id=v.id AND h.revision=v.revision
         WHERE v.scope=? AND v.generation=? AND {live}"
        ),
        args,
    )
    .await?;
    Ok(row.get::<i64>(0)? == hits.len() as i64)
}

impl Engine {
    async fn repair(&self, db: Connection, g: &Generation, entry: &Entry) -> Result<()> {
        if vector::read(&self.root, &entry.blob, &entry.digest, &g.space).is_ok() {
            return Ok(());
        }
        let tx = db.transaction().await?;
        let (scope, id, rev) = entry.reference.key();
        let removed = tx
            .execute(
                "DELETE FROM vector_records WHERE scope=? AND generation=? AND id=?
             AND revision=? AND blob_id=? AND digest=?",
                (
                    scope,
                    g.id.as_str(),
                    id,
                    rev,
                    entry.blob.as_str(),
                    entry.digest.as_str(),
                ),
            )
            .await?;
        if removed != 1 {
            return Err(Error::RefreshRequired);
        }
        vector::missing(&tx, &entry.reference).await?;
        self.segments.invalidate(scope);
        tx.commit().await.map_err(|_| Error::OutcomeUnknown)?;
        self.events.send_replace(());
        Ok(())
    }

    pub(crate) async fn search_partitions(
        &self,
        a: &Actor,
        g: Generation,
        query: Vec<f32>,
        limit: usize,
    ) -> Result<SemanticPage> {
        let mut permit = self.segments.runner.clone().lock_owned().await;
        let (policy, snapshot, at, mut page) = {
            let _guard = self.gate.lock().await;
            let db = self.connect().await?;
            let policy = self.authorize(&db, a, &g.scope, Rights::READ).await?;
            if vector::generation(&db, &g.scope, "active").await?.as_ref() != Some(&g) {
                return Err(Error::RefreshRequired);
            }
            let at = history::now()? / 1_000_000;
            let (snapshot, reuse) = self.segments.snapshot(&g, at)?;
            let page = match reuse {
                Some(old) if old.changed.is_empty() => Page::Warm(old.page),
                Some(old) => Page::Cold(
                    members(&db, &g, Selection::Changed(&old.changed), at).await?,
                    Some(old),
                ),
                None => Page::Cold(members(&db, &g, Selection::After(""), at).await?, None),
            };
            (policy, snapshot, at, page)
        };
        let mut first_page = true;
        let mut hits = Vec::new();
        let mut partial = false;
        let mut expires = None;
        let query: Arc<[f32]> = query.into();
        loop {
            let root = self.root.clone();
            let factory = self.index.clone();
            let q = query.clone();
            let lease = snapshot.clone();
            let cold = matches!(page, Page::Cold(..));
            // A cancelled caller must not release the CPU admission permit while
            // its blocking builder is still using a full page of memory.
            let (hold, result) = tokio::task::spawn_blocking(move || {
                let result = page.score(factory.as_ref(), &lease, &root, &q, limit);
                (permit, result)
            })
            .await
            .map_err(|_| Error::Unavailable)?;
            permit = hold;
            let _guard = self.gate.lock().await;
            let db = self.connect().await?;
            if self.authorize(&db, a, &g.scope, Rights::READ).await? != policy
                || vector::generation(&db, &g.scope, "active").await?.as_ref() != Some(&g)
            {
                return Err(Error::RefreshRequired);
            }
            let Scored {
                block,
                hits: best,
                partial: clipped,
            } = match result {
                Ok(success) => success,
                Err(failure) => {
                    self.segments.accept(&snapshot, None, at)?;
                    if let Some(entry) = failure.damaged {
                        self.repair(db, &g, &entry).await?;
                    }
                    return Err(failure.error);
                }
            };
            if cold {
                self.reads
                    .segments
                    .fetch_add(block.built as u64, Ordering::Relaxed);
            }
            if let Some(end) = block.expires {
                expires = Some(end.min(expires.unwrap_or(end)));
            }
            let now = history::now()? / 1_000_000;
            if now < at || expires.is_some_and(|end| now >= end) {
                self.segments.invalidate(&g.scope);
                return Err(Error::RefreshRequired);
            }
            self.segments
                .accept(&snapshot, (first_page && cold).then_some(&block), at)?;
            first_page = false;
            partial |= clipped;
            hits.extend(best);
            hits.sort_unstable_by(|x, y| {
                y.score
                    .total_cmp(&x.score)
                    .then_with(|| x.reference.address.id.cmp(&y.reference.address.id))
            });
            hits.truncate(limit);
            if let Some(after) = &block.after {
                page = Page::Cold(members(&db, &g, Selection::After(after), at).await?, None);
                continue;
            }
            let coverage = if partial {
                Coverage::Partial
            } else {
                vector::coverage(&db, &g.scope).await?
            };
            if !eligible(&db, &g, &hits).await? {
                self.segments.invalidate(&g.scope);
                return Err(Error::RefreshRequired);
            }
            return Ok(SemanticPage {
                generation: g,
                hits,
                coverage,
            });
        }
    }
}
