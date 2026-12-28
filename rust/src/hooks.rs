//! Host lifecycle and explicit proposal promotion. Tool input cannot enable capture.
use crate::{
    Actor, Address, Command, Engine, Error, Indexing, LeadLine, LearnState, Learning, Receipt, Ref,
    Result, Rights, SourceEvent, TaggedLines, capture, store,
};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Accept {
    pub event: String,
    pub index: usize,
    pub correction: Option<String>,
}

impl Engine {
    /// Set a host binding, not a global preference. No content is captured on this call.
    pub async fn set_capture(
        &self,
        a: &Actor,
        scope: &str,
        target: &Actor,
        enabled: bool,
    ) -> Result<()> {
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        self.authorize(&db, a, scope, Rights::ADMIN).await?;
        self.authorize(
            &db,
            target,
            scope,
            if enabled { Rights::WRITE } else { Rights::NONE },
        )
        .await?;
        db.execute(
            "INSERT INTO capture_policy(scope,actor,enabled) VALUES(?,?,?)
            ON CONFLICT(scope,actor) DO UPDATE SET enabled=excluded.enabled",
            (scope, target.name.as_str(), i64::from(enabled)),
        )
        .await?;
        Ok(())
    }
    /// A disabled binding does not store or infer anything, including a receipt.
    pub async fn source_event(
        &self,
        a: &Actor,
        scope: &str,
        input: &SourceEvent,
    ) -> Result<Option<Learning>> {
        let Some(event) = self.ingest(a, scope, input, true).await? else {
            return Ok(None);
        };
        Ok(Some(self.learn_local(a, scope, event).await?))
    }
    pub async fn learn_local(&self, a: &Actor, scope: &str, event: Learning) -> Result<Learning> {
        if event.state == LearnState::Pending {
            self.learn(
                a,
                scope,
                &event.id,
                &TaggedLines,
                &LeadLine,
                Duration::from_secs(30),
            )
            .await
        } else {
            Ok(event)
        }
    }
    pub async fn review(&self, a: &Actor, scope: &str, event: &str) -> Result<Learning> {
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        self.authorize(&db, a, scope, Rights::READ).await?;
        capture::status(&db, scope, event).await
    }
    /// Accept one reviewed proposal once; a different correction must use `revise`.
    pub async fn accept(&self, a: &Actor, scope: &str, choice: Accept) -> Result<Receipt> {
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        let tx = db.transaction().await?;
        self.authorize(&tx, a, scope, Rights::WRITE).await?;
        let id = choice.event.as_str();
        let event = capture::status(&tx, scope, id).await?;
        if event.state != LearnState::Ready {
            return Err(Error::Conflict);
        }
        let p = event.proposals.get(choice.index).ok_or(Error::NotFound)?;
        let slot = i64::try_from(choice.index).map_err(|_| Error::Invalid("bad proposal index"))?;
        let key = format!("accept:{id}:{slot}");
        let fingerprint =
            store::digest(&serde_json::to_vec(&choice).map_err(|_| Error::Integrity)?);
        let prior = tx
            .query(
                "SELECT memory,fingerprint FROM accepted WHERE scope=? AND event=? AND slot=?",
                (scope, id, slot),
            )
            .await?
            .next()
            .await?;
        let reference = if let Some(row) = prior {
            if row.get::<String>(1)? != fingerprint {
                return Err(Error::Conflict);
            }
            Ref {
                address: Address {
                    scope: scope.into(),
                    id: row.get(0)?,
                },
                revision: 1,
            }
        } else {
            let (origin, source) = capture::source(&tx, scope, id).await?;
            if !p.valid(&source) {
                return Err(Error::Integrity);
            }
            let basis = if choice.correction.is_some() {
                crate::Basis::Asserted
            } else {
                crate::Basis::Inferred
            };
            let cmd = Command {
                scope: scope.into(),
                key: key.clone(),
                statement: choice.correction.unwrap_or_else(|| p.statement.clone()),
                origin,
                source,
                rationale: p.rationale.clone(),
                aliases: vec![],
                effective_from: None,
            };
            cmd.validate()?;
            let r = store::append(&tx, a, None, &cmd, &fingerprint, basis).await?;
            tx.execute(
                "INSERT INTO accepted(scope,event,slot,memory,fingerprint) VALUES(?,?,?,?,?)",
                (scope, id, slot, r.address.id.as_str(), fingerprint),
            )
            .await?;
            r
        };
        self.segments.changed(&reference);
        self.invalidate(scope);
        tx.commit().await.map_err(|_| Error::OutcomeUnknown)?;
        self.events.send_replace(());
        Ok(Receipt {
            reference,
            key,
            indexing: Indexing::Pending,
        })
    }
}
