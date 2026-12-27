//! Local owner leases. SQL, not the coalesced wake signal, is the queue.
use crate::sql::Connection;
use crate::{Actor, Address, Engine, Error, Ref, Result, Rights, history};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use uuid::Uuid;

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Pending,
    Claimed,
    Dispatching,
    Done,
    Failed,
    Uncertain,
    Dead,
    Superseded,
}
#[derive(Debug, Serialize)]
pub struct Job {
    pub reference: Ref,
    pub state: JobState,
    pub attempts: i64,
}
/// An unreplayable worker capability. Never part of an agent-facing packet.
pub struct Claim {
    target: Ref,
    token: String,
    actor: String,
    policy: i64,
}
impl Claim {
    pub fn reference(&self) -> &Ref {
        &self.target
    }
}
pub enum Outcome {
    Done,
    Failed,
    Uncertain,
}
#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Resolution {
    Retry,
    ConfirmedNotSent,
    DeadLetter,
}

impl Engine {
    /// Subscribe before the initial drain; later commits and full batches wake the host.
    pub fn work_events(&self) -> tokio::sync::watch::Receiver<()> {
        self.events.subscribe()
    }

    // Exclusive directory ownership means a prior session cannot still publish here.
    async fn recover(&self, db: &Connection, scope: &str) -> Result<()> {
        db.execute("UPDATE outbox SET state=CASE WHEN state='dispatching' THEN 'uncertain' ELSE 'pending' END,
            holder=NULL,claim_id=NULL,lease_until=NULL
            WHERE scope=? AND state IN ('claimed','dispatching') AND (holder<>? OR lease_until<=?)",
            (scope,self.session.to_string(),history::now()?)).await?;
        Ok(())
    }
    /// Return the first 128 jobs, placing unresolved work before terminal records.
    pub async fn jobs(&self, a: &Actor, scope: &str) -> Result<Vec<Job>> {
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        self.authorize(&db, a, scope, Rights::READ).await?;
        self.recover(&db, scope).await?;
        let mut rows = db
            .query(
                "SELECT id,revision,state,attempts FROM outbox WHERE scope=?
            ORDER BY state IN ('done','superseded'),id,revision DESC LIMIT 128",
                [scope],
            )
            .await?;
        let mut jobs = vec![];
        while let Some(row) = rows.next().await? {
            let reference = Ref {
                address: Address {
                    scope: scope.into(),
                    id: row.get(0)?,
                },
                revision: row.get(1)?,
            };
            let state = serde_json::from_value(serde_json::Value::String(row.get(2)?))
                .map_err(|_| Error::Integrity)?;
            jobs.push(Job {
                reference,
                state,
                attempts: row.get(3)?,
            });
        }
        Ok(jobs)
    }
    pub async fn claim(&self, a: &Actor, scope: &str, lease: Duration) -> Result<Option<Claim>> {
        let micros = i64::try_from(lease.as_micros()).map_err(|_| Error::Clock)?;
        if micros < 1 || lease > Duration::from_secs(3600) {
            return Err(Error::Invalid("invalid lease"));
        }
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        let tx = db.transaction().await?;
        let policy = self.authorize(&tx, a, scope, Rights::ADMIN).await?;
        self.recover(&tx, scope).await?;
        let row = tx
            .query(
                "SELECT o.id,o.revision FROM outbox o JOIN live_heads h
            ON h.scope=o.scope AND h.id=o.id AND h.revision=o.revision
            WHERE o.scope=? AND o.state='pending' ORDER BY o.attempts,o.id LIMIT 1",
                [scope],
            )
            .await?
            .next()
            .await?;
        let Some(row) = row else {
            tx.commit().await?;
            return Ok(None);
        };
        let target = Ref {
            address: Address {
                scope: scope.to_owned(),
                id: row.get(0)?,
            },
            revision: row.get(1)?,
        };
        let token = Uuid::new_v4().to_string();
        let deadline = history::now()?.checked_add(micros).ok_or(Error::Clock)?;
        if tx.execute("UPDATE outbox SET state='claimed',attempts=attempts+1,holder=?,claim_id=?,lease_until=?
            WHERE scope=? AND id=? AND revision=? AND state='pending'",
            (self.session.to_string(),token.as_str(),deadline,scope,target.address.id.as_str(),target.revision)).await?!=1 {return Err(Error::Conflict)}
        tx.commit().await.map_err(|_| Error::OutcomeUnknown)?;
        Ok(Some(Claim {
            target,
            token,
            actor: a.name.clone(),
            policy,
        }))
    }
    /// Mark before a non-idempotent external send. Interruption now requires reconciliation.
    pub async fn dispatch(&self, a: &Actor, c: &Claim) -> Result<()> {
        self.transition(a, c, "dispatching").await
    }
    pub async fn finish(&self, a: &Actor, c: &Claim, outcome: Outcome) -> Result<()> {
        let state = match outcome {
            Outcome::Done => "done",
            Outcome::Failed => "failed",
            Outcome::Uncertain => "uncertain",
        };
        self.transition(a, c, state).await?;
        self.progress.send_replace(());
        Ok(())
    }
    async fn transition(&self, a: &Actor, c: &Claim, state: &str) -> Result<()> {
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        self.transition_in(&db, a, c, state).await
    }
    pub(crate) async fn check_claim(&self, db: &Connection, a: &Actor, c: &Claim) -> Result<()> {
        let (scope, id, rev) = c.reference().key();
        let policy = self.authorize(db, a, scope, Rights::ADMIN).await?;
        if c.actor != a.name
            || policy != c.policy
            || db
                .query(
                    "SELECT 1 FROM outbox
            WHERE scope=? AND id=? AND revision=? AND claim_id=? AND holder=? AND lease_until>?
            AND state IN ('claimed','dispatching')",
                    (
                        scope,
                        id,
                        rev,
                        c.token.as_str(),
                        self.session.to_string(),
                        history::now()?,
                    ),
                )
                .await?
                .next()
                .await?
                .is_none()
        {
            return Err(Error::Conflict);
        }
        Ok(())
    }
    pub(crate) async fn transition_in(
        &self,
        db: &Connection,
        a: &Actor,
        c: &Claim,
        state: &str,
    ) -> Result<()> {
        let (scope, id, rev) = c.target.key();
        let current = self.authorize(db, a, scope, Rights::ADMIN).await?;
        if c.actor != a.name || c.policy != current {
            return Err(Error::Conflict);
        }
        let changed=db.execute("UPDATE outbox SET state=? WHERE scope=? AND id=? AND revision=? AND claim_id=?
            AND holder=? AND lease_until>? AND (state='claimed' OR (state='dispatching' AND ?<>'dispatching'))",
            (state,scope,id,rev,c.token.as_str(),self.session.to_string(),history::now()?,state)).await?;
        if changed != 1 {
            return Err(Error::Conflict);
        }
        Ok(())
    }
    /// Only verified absence of a previous send can reset an uncertain job.
    pub async fn resolve_job(&self, a: &Actor, r: &Ref, action: Resolution) -> Result<()> {
        let (scope, id, rev) = r.key();
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        self.authorize(&db, a, scope, Rights::ADMIN).await?;
        self.recover(&db, scope).await?;
        let (next, before, other) = match action {
            Resolution::Retry => ("pending", "failed", "failed"),
            Resolution::ConfirmedNotSent => ("pending", "uncertain", "uncertain"),
            Resolution::DeadLetter => ("dead", "failed", "uncertain"),
        };
        if db
            .execute(
                "UPDATE outbox SET state=?,claim_id=NULL,holder=NULL,lease_until=NULL
            WHERE scope=? AND id=? AND revision=? AND state IN (?,?)",
                (next, scope, id, rev, before, other),
            )
            .await?
            != 1
        {
            return Err(Error::Conflict);
        }
        if next == "pending" {
            self.events.send_replace(());
        }
        Ok(())
    }
    /// Drain idempotent local work only. No database gate is held over the callback.
    pub async fn drain<F, Fut>(
        &self,
        a: &Actor,
        scope: &str,
        limit: usize,
        mut work: F,
    ) -> Result<usize>
    where
        F: FnMut(Ref) -> Fut,
        Fut: std::future::Future<Output = Outcome>,
    {
        if !(1..=128).contains(&limit) {
            return Err(Error::Invalid("expected batch size 1..128"));
        }
        for n in 0..limit {
            let Some(c) = self.claim(a, scope, Duration::from_secs(60)).await? else {
                return Ok(n);
            };
            let outcome = work(c.target.clone()).await;
            self.finish(a, &c, outcome).await?;
        }
        self.events.send_replace(());
        Ok(limit)
    }
}

impl Engine {
    /// Subscribe before checking the receipt so publication cannot race the wait.
    pub async fn index_status(&self, a: &Actor, r: &Ref, wait: bool) -> Result<Job> {
        let mut changes = self.progress.subscribe();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let mut wait = wait;
        loop {
            let status = {
                let _guard = self.gate.lock().await;
                let db = self.connect().await?;
                self.authorize(&db, a, &r.address.scope, Rights::READ)
                    .await?;
                let row = crate::store::one(
                    &db,
                    "SELECT state,attempts FROM outbox WHERE scope=? AND id=? AND revision=?",
                    r.key(),
                )
                .await?;
                Job {
                    reference: r.clone(),
                    state: serde_json::from_value(serde_json::Value::String(row.get(0)?))
                        .map_err(|_| Error::Integrity)?,
                    attempts: row.get(1)?,
                }
            };
            if !wait || !matches!(status.state, JobState::Pending | JobState::Claimed) {
                return Ok(status);
            }
            wait = matches!(
                tokio::time::timeout_at(deadline, changes.changed()).await,
                Ok(Ok(()))
            );
        }
    }
}
