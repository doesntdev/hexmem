//! Capture commits raw evidence first. Proposals are not decisions.
use crate::sql::Connection;
use crate::{
    Actor, Engine, Error, Extract, Proposal, Result, Rights, Summary, history,
    store::{digest, one},
};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use uuid::Uuid;

#[derive(Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SourceEvent {
    pub key: String,
    pub origin: String,
    pub text: String,
}
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LearnState {
    Pending,
    Uncertain,
    Failed,
    Ready,
}
#[derive(Debug, Serialize)]
pub struct Learning {
    pub id: String,
    pub state: LearnState,
    pub proposals: Vec<Proposal>,
    pub summary: Option<String>,
}

pub(crate) async fn status(db: &Connection, scope: &str, id: &str) -> Result<Learning> {
    let row = one(
        db,
        "SELECT state,proposals,summary FROM source_events WHERE scope=? AND id=?",
        (scope, id),
    )
    .await?;
    Ok(Learning {
        id: id.into(),
        state: serde_json::from_value(serde_json::Value::String(row.get(0)?))
            .map_err(|_| Error::Integrity)?,
        proposals: serde_json::from_str(&row.get::<String>(1)?).map_err(|_| Error::Integrity)?,
        summary: row.get(2)?,
    })
}

pub(crate) async fn source(db: &Connection, scope: &str, id: &str) -> Result<(String, String)> {
    let row = one(
        db,
        "SELECT origin,body,digest FROM source_events WHERE scope=? AND id=?",
        (scope, id),
    )
    .await?;
    let crate::sql::Value::Blob(body) = row.get_value(1)? else {
        return Err(Error::Integrity);
    };
    let body = crate::archive::decode(db, (scope, id, 0), body).await?;
    if digest(&body) != row.get::<String>(2)? {
        return Err(Error::Integrity);
    }
    Ok((
        row.get(0)?,
        String::from_utf8(body).map_err(|_| Error::Integrity)?,
    ))
}

impl Engine {
    /// Explicitly preserve this source. Automatic host hooks require separate consent.
    pub async fn capture(&self, a: &Actor, scope: &str, event: &SourceEvent) -> Result<Learning> {
        self.ingest(a, scope, event, false)
            .await?
            .ok_or(Error::NotFound)
    }
    pub(crate) async fn ingest(
        &self,
        a: &Actor,
        scope: &str,
        event: &SourceEvent,
        automatic: bool,
    ) -> Result<Option<Learning>> {
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        let tx = db.transaction().await?;
        self.authorize(&tx, a, scope, Rights::WRITE).await?;
        if automatic
            && tx
                .query(
                    "SELECT 1 FROM capture_policy WHERE scope=? AND actor=? AND enabled=1",
                    (scope, a.name.as_str()),
                )
                .await?
                .next()
                .await?
                .is_none()
        {
            return Ok(None);
        }
        for (s, max) in [
            (scope, 256),
            (&event.key, 256),
            (&event.origin, 4096),
            (&event.text, 16 * 1024 * 1024),
        ] {
            if s.len() > max || s.trim().is_empty() || s.contains('\0') {
                return Err(Error::Invalid("invalid source event"));
            }
        }
        crate::lifecycle::check_key(&tx, scope, "event", &a.name, &event.key).await?;
        let hash = digest(event.text.as_bytes());
        let prior=tx.query("SELECT id,digest,origin FROM source_events WHERE scope=? AND actor=? AND request_key=?",(scope,a.name.as_str(),event.key.as_str())).await?.next().await?;
        let id = if let Some(row) = prior {
            if row.get::<String>(1)? != hash || row.get::<String>(2)? != event.origin {
                return Err(Error::Conflict);
            }
            row.get::<String>(0)?
        } else {
            let id = Uuid::new_v4().to_string();
            let now = history::tick(&tx).await?;
            let body = crate::archive::encode(&tx, (scope, &id, 0), event.text.as_bytes()).await?;
            tx.execute("INSERT INTO source_events(scope,id,actor,request_key,origin,body,digest,recorded_at)
                VALUES(?,?,?,?,?,?,?,?)",(scope,id.as_str(),a.name.as_str(),event.key.as_str(),event.origin.as_str(),body,hash,now)).await?;
            id
        };
        let result = status(&tx, scope, &id).await?;
        tx.commit().await.map_err(|_| Error::OutcomeUnknown)?;
        Ok(Some(result))
    }
    /// Leave a durable uncertainty marker before provider dispatch, including on cancellation.
    pub async fn learn(
        &self,
        a: &Actor,
        scope: &str,
        id: &str,
        extract: &impl Extract,
        summary: &impl Summary,
        timeout: Duration,
    ) -> Result<Learning> {
        let claim = Uuid::new_v4().to_string();
        let (text, policy) = {
            let _guard = self.gate.lock().await;
            let db = self.connect().await?;
            let policy = self.authorize(&db, a, scope, Rights::WRITE).await?;
            let (_, text) = source(&db, scope, id).await?;
            if db
                .execute(
                    "UPDATE source_events SET state='uncertain',claim=?,extractor=?,summarizer=?
                WHERE scope=? AND id=? AND state='pending'",
                    (
                        claim.as_str(),
                        extract.version(),
                        summary.version(),
                        scope,
                        id,
                    ),
                )
                .await?
                != 1
            {
                return Err(Error::Conflict);
            }
            (text, policy)
        };
        let result = tokio::time::timeout(timeout, async {
            tokio::join!(extract.extract(&text), summary.summarize(&text))
        })
        .await;
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        if self.authorize(&db, a, scope, Rights::WRITE).await? != policy {
            return Err(Error::Conflict);
        }
        let (state, proposals, summary) = match result {
            Ok((Ok(items), Ok(summary)))
                if !summary.trim().is_empty()
                    && !summary.contains('\0')
                    && items.iter().all(|p| p.valid(&text)) =>
            {
                (
                    "ready",
                    serde_json::to_string(&items).map_err(|_| Error::Integrity)?,
                    Some(summary),
                )
            }
            Err(_) | Ok((Err(Error::OutcomeUnknown), _)) | Ok((_, Err(Error::OutcomeUnknown))) => {
                ("uncertain", "[]".into(), None)
            }
            _ => ("failed", "[]".into(), None),
        };
        if db.execute("UPDATE source_events SET state=?,proposals=?,summary=?,claim=NULL WHERE scope=? AND id=? AND claim=?",
            (state,proposals,summary,scope,id,claim)).await?!=1{return Err(Error::Conflict)}
        status(&db, scope, id).await
    }
    pub async fn retry_learning(
        &self,
        a: &Actor,
        scope: &str,
        id: &str,
        confirmed_not_sent: bool,
    ) -> Result<()> {
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        self.authorize(&db, a, scope, Rights::ADMIN).await?;
        let before = if confirmed_not_sent {
            "uncertain"
        } else {
            "failed"
        };
        if db.execute("UPDATE source_events SET state='pending',claim=NULL WHERE scope=? AND id=? AND state=?",(scope,id,before)).await?!=1{return Err(Error::Conflict)}
        Ok(())
    }
}
