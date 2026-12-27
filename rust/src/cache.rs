//! Content-free counters: no keys, prompts, statements or identity labels.
use crate::Engine;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Default)]
pub(crate) struct Counters {
    pub opens: AtomicU64,
    pub shared: AtomicU64,
    pub local: AtomicU64,
    pub reason: AtomicU64,
    pub segments: AtomicU64,
}
#[derive(Clone, Copy, Debug)]
pub struct ReadStats {
    pub database_opens: u64,
    pub shared_hits: u64,
    pub task_hits: u64,
    pub reason_hits: u64,
    pub segments_loaded: u64,
}
impl Engine {
    pub fn read_stats(&self) -> ReadStats {
        ReadStats {
            database_opens: self.reads.opens.load(Ordering::Relaxed),
            shared_hits: self.reads.shared.load(Ordering::Relaxed),
            task_hits: self.reads.local.load(Ordering::Relaxed),
            reason_hits: self.reads.reason.load(Ordering::Relaxed),
            segments_loaded: self.reads.segments.load(Ordering::Relaxed),
        }
    }
}

use crate::{Actor, Address, Error, Record, Result, history};
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, Weak},
};
use uuid::Uuid;

// All cache reads, invalidations and deliveries hold the same engine gate.
// The map's sole strong reference represents the permission/head generation.
// Evict before commit, even if commit may fail. L0 never owns a record.
#[derive(Clone, Hash, PartialEq, Eq)]
struct Key {
    session: Uuid,
    actor: String,
    scope: String,
    id: String,
}
struct Entry {
    key: Key,
    record: Record,
    expiry: Option<i64>,
}
#[derive(Default)]
struct Directory {
    map: HashMap<Key, Arc<Entry>>,
    fifo: VecDeque<Key>,
}
#[derive(Default)]
pub(crate) struct Hot(Mutex<Directory>);
tokio::task_local! {static LOCAL:RefCell<Weak<Entry>>;}
const MAX_ENTRIES: usize = 1024;
fn task_slot(entry: &Arc<Entry>) {
    let _ = LOCAL.try_with(|slot| slot.replace(Arc::downgrade(entry)));
}
fn validate(expiry: Option<i64>) -> Result<()> {
    if let Some(end) = expiry
        && end <= history::now()? / 1_000_000
    {
        return Err(Error::NotFound);
    }
    Ok(())
}
impl Engine {
    /// Bind an L0 slot to this async task, never an OS thread.
    pub async fn with_task<F: Future>(&self, f: F) -> F::Output {
        LOCAL.scope(RefCell::new(Weak::new()), f).await
    }
    fn cache_key(&self, a: &Actor, address: &Address) -> Result<Key> {
        if a.session != self.session {
            return Err(Error::NotFound);
        }
        Ok(Key {
            session: a.session,
            actor: a.name.clone(),
            scope: address.scope.clone(),
            id: address.id.clone(),
        })
    }
    pub(crate) fn cached(&self, a: &Actor, address: &Address) -> Result<Option<Record>> {
        let key = self.cache_key(a, address)?;
        if let Some(e) = LOCAL.try_with(|l| l.borrow().upgrade()).ok().flatten()
            && e.key == key
        {
            validate(e.expiry)?;
            self.reads.local.fetch_add(1, Ordering::Relaxed);
            return Ok(Some(e.record.clone()));
        }
        let dir = self.hot.0.lock().map_err(|_| Error::Integrity)?;
        let Some(e) = dir.map.get(&key) else {
            return Ok(None);
        };
        validate(e.expiry)?;
        task_slot(e);
        self.reads.shared.fetch_add(1, Ordering::Relaxed);
        Ok(Some(e.record.clone()))
    }
    pub(crate) fn warm(&self, a: &Actor, record: &Record, expiry: Option<i64>) -> Result<()> {
        validate(expiry)?;
        if record.statement.len() > 8192 {
            return Ok(());
        }
        let key = self.cache_key(a, &record.reference.address)?;
        let mut dir = self.hot.0.lock().map_err(|_| Error::Integrity)?;
        if dir.map.len() >= MAX_ENTRIES
            && let Some(old) = dir.fifo.pop_front()
        {
            dir.map.remove(&old);
        }
        let e = Arc::new(Entry {
            key: key.clone(),
            record: record.clone(),
            expiry,
        });
        task_slot(&e);
        dir.fifo.push_back(key.clone());
        dir.map.insert(key, e);
        Ok(())
    }
    pub(crate) fn invalidate(&self, scope: &str) {
        self.reasons.invalidate(scope);
        let mut dir = self.hot.0.lock().unwrap_or_else(|err| err.into_inner());
        dir.map.retain(|key, _| key.scope != scope);
        dir.fifo.retain(|key| key.scope != scope);
    }
    pub async fn trim_cache(&self) {
        let _guard = self.gate.lock().await;
        self.reasons.reset();
        self.segments.reset();
        *self.hot.0.lock().unwrap_or_else(|err| err.into_inner()) = Directory::default();
    }
}
