use crate::history::LIVE;
use crate::sql::{Connection, Value};
use crate::{Actor, Address, Engine, Error, Ref, Result, Rights, history, lexical, store::one};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Serialize, Deserialize, schemars::JsonSchema, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Relation {
    ContradictedBy,
    SupportedBy,
    VerifiedBy,
    DerivedFrom,
    RejectedBecause,
    Related,
}

#[derive(Debug, Serialize, Clone)]
pub struct Edge {
    pub subject: Ref,
    pub relation: Relation,
    pub object: Ref,
    pub author: String,
    pub recorded_at: i64,
}
#[derive(Debug, Serialize, Clone)]
pub struct Walk {
    pub edges: Vec<Edge>,
    pub disputed: bool,
    pub partial: bool,
}

impl Engine {
    /// A relationship is an assertion about two specific revisions. It never creates a direct quote.
    pub async fn link(
        &self,
        actor: &Actor,
        subject: &Ref,
        relation: Relation,
        object: &Ref,
    ) -> Result<()> {
        let (scope, id, rev) = subject.key();
        if scope != object.address.scope || subject == object {
            return Err(Error::NotFound);
        }
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        let tx = db.transaction().await?;
        self.authorize(&tx, actor, scope, Rights::WRITE).await?;
        for node in [subject, object] {
            ensure_ref(&tx, node).await?;
        }
        if relation == Relation::VerifiedBy {
            self.authorize(&tx, actor, scope, Rights::ADMIN).await?;
            if history::record(&tx, object).await?.basis != crate::Basis::Observed {
                return Err(Error::Invalid("verification requires a host observation"));
            }
        }
        let name = serde_json::to_value(relation).map_err(|_| Error::Integrity)?;
        let now = history::tick(&tx).await?;
        let added=tx.execute("INSERT INTO edges(scope,subject,subject_rev,relation,object_id,object_rev,author,recorded_at)
            VALUES(?,?,?,?,?,?,?,?) ON CONFLICT DO NOTHING",
            (scope,id,rev,name.as_str().ok_or(Error::Integrity)?,object.address.id.as_str(),object.revision,actor.name.as_str(),now)).await?;
        if added != 0 {
            lexical::bump(&tx, scope).await?;
        }
        self.invalidate(scope);
        tx.commit().await.map_err(|_| Error::OutcomeUnknown)
    }
    pub async fn walk(&self, actor: &Actor, root: &Ref, budget: usize) -> Result<Walk> {
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        self.authorize(&db, actor, &root.address.scope, Rights::READ)
            .await?;
        ensure_ref(&db, root).await?;
        traverse(&db, root, budget).await
    }
}

pub(crate) async fn ensure_ref(db: &Connection, r: &Ref) -> Result<()> {
    one(
        db,
        "SELECT 1 FROM revisions WHERE scope=? AND id=? AND revision=?",
        r.key(),
    )
    .await?;
    Ok(())
}

/// One parameterized query per breadth-first frontier. Follow only outgoing assertions;
/// a counterexample to a premise does not automatically contradict the root.
pub(crate) async fn traverse(db: &Connection, root: &Ref, budget: usize) -> Result<Walk> {
    if !(1..=128).contains(&budget) {
        return Err(Error::Invalid("edge budget must be 1..128"));
    }
    let scope = &root.address.scope;
    let first = (root.address.id.clone(), root.revision);
    let mut frontier = vec![first.clone()];
    let mut seen = BTreeSet::from([first]);
    let mut out = Walk {
        edges: vec![],
        disputed: false,
        partial: false,
    };
    while !frontier.is_empty() {
        let slots = std::iter::repeat_n("(?,?)", frontier.len())
            .collect::<Vec<_>>()
            .join(",");
        let mut params = Vec::with_capacity(frontier.len() * 2 + 2);
        for (id, rev) in frontier.drain(..) {
            params.push(Value::from(id));
            params.push(rev.into());
        }
        params.push(scope.as_str().into());
        params.push(((budget - out.edges.len() + 1) as i64).into());
        let sql = format!(
            "WITH frontier(id,rev) AS (VALUES {slots})
             SELECT e.subject,e.subject_rev,e.relation,e.object_id,e.object_rev,e.author,e.recorded_at
             FROM frontier AS f
             CROSS JOIN edges AS e INDEXED BY sqlite_autoindex_edges_1
               ON e.subject=f.id AND e.subject_rev=f.rev
             CROSS JOIN heads AS h INDEXED BY sqlite_autoindex_heads_1
               ON e.scope=h.scope AND e.object_id=h.id AND e.object_rev=h.revision
             WHERE e.scope=? AND {LIVE}
             ORDER BY e.relation,e.subject,e.subject_rev,e.object_id,e.object_rev LIMIT ?"
        );
        let mut rows = db.query(sql, params).await?;
        while let Some(row) = rows.next().await? {
            if out.edges.len() == budget {
                out.partial = true;
                return Ok(out);
            }
            let node = |id, revision| Ref {
                address: Address {
                    scope: scope.clone(),
                    id,
                },
                revision,
            };
            let subject = node(row.get(0)?, row.get(1)?);
            let object = node(row.get(3)?, row.get(4)?);
            let relation: Relation = serde_json::from_value(serde_json::Value::String(row.get(2)?))
                .map_err(|_| Error::Integrity)?;
            out.disputed |= &subject == root && relation == Relation::ContradictedBy;
            let key = (object.address.id.clone(), object.revision);
            if seen.insert(key.clone()) {
                frontier.push(key)
            }
            out.edges.push(Edge {
                subject,
                object,
                relation,
                author: row.get(5)?,
                recorded_at: row.get(6)?,
            });
        }
    }
    Ok(out)
}
