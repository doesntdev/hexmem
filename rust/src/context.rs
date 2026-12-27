use crate::{
    Actor, Engine, Error, Reason, Record, Ref, Result, Rights, Walk, evidence, graph, history,
    store::one,
};
use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, sync::Mutex};
use turso::Connection;
use uuid::Uuid;

#[derive(
    Clone, Copy, Debug, Serialize, Deserialize, schemars::JsonSchema, PartialEq, Eq, PartialOrd, Ord,
)]
#[serde(rename_all = "snake_case")]
pub enum Depth {
    Resolve,
    Recall,
    Explain,
    Support,
    Inspect,
    Investigate,
}

#[derive(Debug, Serialize, Clone)]
pub struct Context {
    pub cursor: String,
    pub reference: Ref,
    pub current: bool,
    pub record: Option<Record>,
    pub reason: Option<Reason>,
    pub origin: Option<String>,
    pub graph: Option<Walk>,
    pub passage: Option<String>,
    pub history: Vec<Ref>,
    pub partial: bool,
}

#[derive(Clone)]
struct Snapshot {
    actor: String,
    reference: Ref,
    policy: i64,
    generation: i64,
}
#[derive(Default)]
pub(crate) struct Cursors(Mutex<VecDeque<(String, Snapshot)>>);
impl Cursors {
    fn save(&self, s: Snapshot) -> Result<String> {
        let key = Uuid::new_v4().to_string();
        let mut entries = self.0.lock().map_err(|_| Error::RefreshRequired)?;
        if entries.len() >= 1024 {
            entries.pop_front();
        }
        entries.push_back((key.clone(), s));
        Ok(key)
    }
    fn resolve(&self, key: &str) -> Result<Snapshot> {
        let entries = self.0.lock().map_err(|_| Error::RefreshRequired)?;
        entries
            .iter()
            .find(|(token, _)| token == key)
            .map(|(_, s)| s.clone())
            .ok_or(Error::RefreshRequired)
    }
}
pub(crate) async fn generation(db: &Connection, r: &Ref) -> Result<i64> {
    Ok(one(
        db,
        "SELECT generation FROM scope_clock WHERE scope=?",
        [r.address.scope.as_str()],
    )
    .await?
    .get(0)?)
}
impl Engine {
    pub async fn context(&self, actor: &Actor, r: &Ref, depth: Depth) -> Result<Context> {
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        let policy = self
            .authorize(&db, actor, &r.address.scope, Rights::READ)
            .await?;
        graph::ensure_ref(&db, r).await?;
        let snapshot = Snapshot {
            actor: actor.name.clone(),
            reference: r.clone(),
            policy,
            generation: generation(&db, r).await?,
        };
        let cursor = self.cursors.save(snapshot.clone())?;
        if depth == Depth::Support {
            let (mut context, _) = self
                .support(&db, actor, r, snapshot.policy, snapshot.generation)
                .await?;
            context.cursor = cursor;
            return Ok(context);
        }
        assemble(&db, r, depth, cursor).await
    }
    pub async fn expand(&self, actor: &Actor, cursor: &str, depth: Depth) -> Result<Context> {
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        let s = self.cursors.resolve(cursor)?;
        let policy = self
            .authorize(&db, actor, &s.reference.address.scope, Rights::READ)
            .await?;
        if s.actor != actor.name
            || policy != s.policy
            || generation(&db, &s.reference).await? != s.generation
        {
            return Err(Error::RefreshRequired);
        }
        if depth == Depth::Support {
            let (mut context, _) = self
                .support(&db, actor, &s.reference, s.policy, s.generation)
                .await?;
            context.cursor = cursor.to_owned();
            return Ok(context);
        }
        assemble(&db, &s.reference, depth, cursor.to_owned()).await
    }
}

pub(crate) async fn assemble(
    db: &Connection,
    r: &Ref,
    depth: Depth,
    cursor: String,
) -> Result<Context> {
    let head = history::resolve(db, &r.address, crate::AsOf::Current).await?;
    let mut out = Context {
        cursor,
        reference: r.clone(),
        current: head == *r,
        record: None,
        reason: None,
        origin: None,
        graph: None,
        passage: None,
        history: vec![],
        partial: false,
    };
    if depth == Depth::Recall {
        out.record = Some(history::record(db, r).await?);
    }
    if depth >= Depth::Explain {
        let packet = evidence::explain_pinned(db, r).await?;
        if depth >= Depth::Inspect
            && let Reason::Documented { quote, .. } = &packet.reason
        {
            out.passage = Some(quote.clone())
        }
        out.record = Some(packet.record);
        out.reason = Some(packet.reason);
        out.origin = Some(packet.origin);
    }
    if depth >= Depth::Support {
        let graph = graph::traverse(db, r, 64).await?;
        out.partial = graph.partial;
        out.graph = Some(graph);
    }
    if depth == Depth::Investigate {
        let mut rows=db.query("SELECT revision FROM revisions WHERE scope=? AND id=? ORDER BY revision DESC LIMIT 65",(r.address.scope.as_str(),r.address.id.as_str())).await?;
        while let Some(row) = rows.next().await? {
            if out.history.len() == 64 {
                out.partial = true;
                break;
            }
            out.history.push(Ref {
                address: r.address.clone(),
                revision: row.get(0)?,
            });
        }
    }
    Ok(out)
}
