//! One authorized scope's most recent projection page. The gate serializes all
//! membership and lease changes. Cached windows never confer access rights.
use super::{Loaded, ROWS, Reuse, capacity};
use crate::{Error, Generation, Ref, Result};
use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex},
};

/// An Arc identifies the exact in-memory membership epoch, not permission.
/// Only the exclusive store owner mutates heads or published projections.
/// Writers replace the epoch under the engine gate *before* commit, including
/// when a commit's outcome might be unknown. A stale worker cannot publish.
struct Snapshot {
    epoch: Arc<Generation>,
    started: i64,
    first: Option<Arc<Loaded>>,
    changed: BTreeSet<String>,
}
impl Snapshot {
    fn valid(&self, g: &Generation, now: i64) -> bool {
        self.epoch.as_ref() == g
            && now >= self.started
            && self
                .first
                .as_ref()
                .and_then(|p| p.expires)
                .is_none_or(|end| now < end)
    }
}
#[derive(Default)]
pub(crate) struct Pool {
    active: Mutex<Option<Snapshot>>,
    pub(super) runner: Arc<tokio::sync::Mutex<()>>,
}
impl Pool {
    pub(crate) fn reset(&self) {
        *self.active.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
    pub(crate) fn invalidate(&self, scope: &str) {
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take_if(|s| s.epoch.scope == scope);
    }
    /// Mark a changed id before its head, retention or projection commit.
    /// Discard the page instead if the change might move a continuation key,
    /// exceed the page budget, or require more than one window of binds.
    pub(crate) fn changed(&self, r: &Ref) {
        let mut active = self.active.lock().unwrap_or_else(|e| e.into_inner());
        let Some(s) = active.as_mut().filter(|s| s.epoch.scope == r.address.scope) else {
            return;
        };
        s.changed.insert(r.address.id.clone());
        if s.changed.len() > ROWS
            || s.first
                .as_ref()
                .is_none_or(|p| p.after.is_some() || p.len + s.changed.len() > capacity(&s.epoch))
        {
            *active = None;
        } else {
            s.epoch = Arc::new((*s.epoch).clone());
        }
    }

    pub(super) fn snapshot(
        &self,
        g: &Generation,
        now: i64,
    ) -> Result<(Arc<Generation>, Option<Reuse>)> {
        let mut active = self.active.lock().map_err(|_| Error::Integrity)?;
        if let Some(s) = active.as_ref()
            && s.valid(g, now)
        {
            let reuse = s.first.as_ref().map(|page| Reuse {
                page: page.clone(),
                changed: s.changed.clone(),
            });
            return Ok((s.epoch.clone(), reuse));
        }
        let epoch = Arc::new(g.clone());
        *active = Some(Snapshot {
            epoch: epoch.clone(),
            started: now,
            first: None,
            changed: BTreeSet::new(),
        });
        Ok((epoch, None))
    }
    pub(super) fn accept(
        &self,
        epoch: &Arc<Generation>,
        first: Option<&Arc<Loaded>>,
        at: i64,
    ) -> Result<()> {
        let mut active = self.active.lock().map_err(|_| Error::Integrity)?;
        let s = active
            .as_mut()
            .filter(|s| Arc::ptr_eq(&s.epoch, epoch))
            .ok_or(Error::RefreshRequired)?;
        if let Some(block) = first {
            s.first = Some(block.clone());
            s.started = at;
            s.changed.clear();
        }
        Ok(())
    }
}
