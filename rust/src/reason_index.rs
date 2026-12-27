//! Materialized support packets. The graph itself carries the exact revision pins.
//! The scope clock also covers additions that did not exist when a packet was built.
use crate::sql::Connection;
use crate::{
    Actor, Context, Depth, Engine, Error, Ref, Result, Rights, context, history, store::one,
};
use std::{
    collections::VecDeque,
    sync::{Mutex, atomic::Ordering},
};
use uuid::Uuid;

struct Materialized {
    actor: String,
    policy: i64,
    generation: i64,
    context: Context,
    valid_until: Option<i64>,
}
#[derive(Default)]
struct State {
    entries: VecDeque<Materialized>,
    projects: VecDeque<(String, Uuid)>,
}
#[derive(Default)]
pub(crate) struct Reasons(Mutex<State>);
/// One active project selection per principal. A newer event cancels the prior ticket.
pub struct Project {
    scope: String,
    actor: String,
    session: Uuid,
    ticket: Uuid,
}
impl Reasons {
    pub(crate) fn invalidate(&self, scope: &str) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entries
            .retain(|entry| entry.context.reference.address.scope != scope)
    }
    pub(crate) fn reset(&self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = State::default()
    }
    fn active(&self, project: &Project) -> Result<()> {
        if self
            .0
            .lock()
            .map_err(|_| Error::Integrity)?
            .projects
            .iter()
            .any(|(actor, ticket)| actor == &project.actor && *ticket == project.ticket)
        {
            Ok(())
        } else {
            Err(Error::RefreshRequired)
        }
    }
}
impl Engine {
    pub(crate) async fn support(
        &self,
        db: &Connection,
        a: &Actor,
        r: &Ref,
        policy: i64,
        generation: i64,
    ) -> Result<(Context, bool)> {
        let now = history::now()? / 1_000_000;
        {
            let state = self.reasons.0.lock().map_err(|_| Error::Integrity)?;
            if let Some(hit) = state.entries.iter().find(|e| {
                e.actor == a.name
                    && e.policy == policy
                    && e.generation == generation
                    && e.context.reference == *r
                    && e.valid_until.is_none_or(|t| now < t)
            }) {
                self.reads.reason.fetch_add(1, Ordering::Relaxed);
                return Ok((hit.context.clone(), false));
            }
        }
        let valid_until = one(
            db,
            "SELECT min(expire_at) FROM heads WHERE scope=? AND expire_at>?",
            (r.address.scope.as_str(), now),
        )
        .await?
        .get::<Option<i64>>(0)?;
        let context = context::assemble(db, r, Depth::Support, String::new()).await?;
        if !context.partial
            && serde_json::to_vec(&context)
                .map_err(|_| Error::Integrity)?
                .len()
                <= 65536
        {
            let mut state = self.reasons.0.lock().map_err(|_| Error::Integrity)?;
            if state.entries.len() >= 128 {
                state.entries.pop_front();
            }
            state.entries.push_back(Materialized {
                actor: a.name.clone(),
                policy,
                generation,
                context: context.clone(),
                valid_until,
            });
        }
        Ok((context, true))
    }
    pub async fn select_project(&self, a: &Actor, scope: &str) -> Result<Project> {
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        self.authorize(&db, a, scope, Rights::READ).await?;
        let ticket = Uuid::new_v4();
        let mut state = self.reasons.0.lock().map_err(|_| Error::Integrity)?;
        state.projects.retain(|(actor, _)| actor != &a.name);
        if state.projects.len() >= 256 {
            state.projects.pop_front();
        }
        state.projects.push_back((a.name.clone(), ticket));
        Ok(Project {
            actor: a.name.clone(),
            scope: scope.into(),
            session: self.session,
            ticket,
        })
    }
    /// Warm explicit references, never a generated prompt. Yield between items so a
    /// concurrent project switch or revocation can fence the next read.
    pub async fn prefetch(&self, a: &Actor, project: &Project, refs: &[Ref]) -> Result<usize> {
        if a.session != self.session
            || a.name != project.actor
            || self.session != project.session
            || refs.iter().any(|r| r.address.scope != project.scope)
        {
            return Err(Error::NotFound);
        }
        if refs.len() > 32 {
            return Err(Error::Invalid("prefetch exceeds 32 entries"));
        }
        self.reasons.active(project)?;
        let mut count = 0;
        for r in refs {
            tokio::task::yield_now().await;
            let _guard = self.gate.lock().await;
            self.reasons.active(project)?;
            let db = self.connect().await?;
            let policy = self.authorize(&db, a, &project.scope, Rights::READ).await?;
            let generation = context::generation(&db, r).await?;
            let (_, built) = self.support(&db, a, r, policy, generation).await?;
            count += usize::from(built);
        }
        Ok(count)
    }
}
