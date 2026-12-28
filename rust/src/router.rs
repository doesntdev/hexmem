//! Scoped, extractive RAG. Only the host may choose local model adapters.
use crate::history::LIVE;
use crate::sql::Connection;
use crate::{
    Actor, Coverage, Embedding, Engine, Error, Packet, Reason, Ref, Relation, Result, Rights, Span,
    evidence, graph, lexical, ranking,
};
use serde::Serialize;
use std::collections::BTreeMap;

/// Generate an ordered extractive answer by selecting verified citations only.
/// The engine never accepts new claims, verification labels or free-form source IDs.
pub trait CitationGenerator: Send + Sync {
    fn generate(&self, question: &str, excerpts: &[Packet]) -> Result<Vec<Span>>;
}
#[derive(Debug, Serialize)]
pub struct Match {
    pub decision: Packet,
    pub opposing: Vec<Packet>,
    pub supporting: Vec<Packet>,
    pub verifications: Vec<Packet>,
    pub disputed: bool,
}
#[derive(Debug, Serialize)]
pub struct Grounded {
    pub matches: Vec<Match>,
    /// Original source hits. Association only, not a documented motive.
    pub leads: Vec<crate::Lead>,
    pub generated: Vec<Reason>,
    pub semantic: Coverage,
    pub partial: bool,
}

async fn current(db: &Connection, scope: &str, refs: Vec<Ref>) -> Result<Vec<Ref>> {
    if refs.is_empty() {
        return Ok(vec![]);
    }
    // IN only constrains the scope prefix on Turso 0.8.4. Keep the bounded
    // list of requested ids on the outside of the nested loop instead.
    let slots = std::iter::repeat_n("(?)", refs.len())
        .collect::<Vec<_>>()
        .join(",");
    let args = refs
        .iter()
        .map(|r| r.address.id.as_str())
        .chain([scope])
        .collect::<Vec<_>>();
    let mut rows = db
        .query(
            format!(
                "WITH wanted(id) AS (VALUES {slots})
                 SELECT h.id,h.revision FROM wanted AS w
                 CROSS JOIN heads AS h INDEXED BY sqlite_autoindex_heads_1 ON h.id=w.id
                 WHERE h.scope=? AND {LIVE}"
            ),
            args,
        )
        .await?;
    let mut by_id = BTreeMap::new();
    while let Some(row) = rows.next().await? {
        by_id.insert(row.get::<String>(0)?, row.get::<i64>(1)?);
    }
    Ok(refs
        .into_iter()
        .filter(|r| r.address.scope == scope && by_id.get(&r.address.id) == Some(&r.revision))
        .collect())
}

async fn version(db: &Connection, scope: &str) -> Result<i64> {
    let row = db
        .query("SELECT generation FROM scope_clock WHERE scope=?", [scope])
        .await?
        .next()
        .await?;
    Ok(match row {
        Some(row) => row.get(0)?,
        None => 0,
    })
}
impl Engine {
    pub async fn contextualize(
        &self,
        a: &Actor,
        scope: &str,
        query: &str,
        model: Option<&dyn Embedding>,
        generator: Option<&dyn CitationGenerator>,
    ) -> Result<Grounded> {
        let (policy, snapshot) = {
            let _guard = self.gate.lock().await;
            let db = self.connect().await?;
            (
                self.authorize(&db, a, scope, Rights::READ).await?,
                version(&db, scope).await?,
            )
        };
        let words = lexical::context_terms(query)?;
        let (hits, semantic) = if let Some(m) = model {
            match self.semantic_search(a, scope, m, query, 32).await {
                Ok(p) => (p.hits, p.coverage),
                // A projection may land during ranking. Keep lexical evidence;
                // policy and head changes still fence the whole packet below.
                Err(Error::RefreshRequired) => (vec![], Coverage::Partial),
                Err(Error::Unavailable | Error::Invalid(_) | Error::Integrity) => {
                    (vec![], Coverage::Unavailable)
                }
                Err(e) => return Err(e),
            }
        } else {
            (vec![], Coverage::Unavailable)
        };
        let mut packet;
        {
            let _guard = self.gate.lock().await;
            let db = self.connect().await?;
            if self.authorize(&db, a, scope, Rights::READ).await? != policy
                || version(&db, scope).await? != snapshot
            {
                return Err(Error::RefreshRequired);
            }
            let (literal, clipped) = lexical::lookup(&db, scope, &words).await?;
            let ranked = ranking::fuse(literal, hits);
            let (leads, partial) = crate::passages::locate(&db, scope, &words).await?;
            packet = Grounded {
                partial: partial || clipped || ranked.len() > 8 || semantic == Coverage::Partial,
                semantic,
                matches: vec![],
                leads,
                generated: vec![],
            };
            let mut roots = current(&db, scope, ranked).await?;
            roots.truncate(8);
            for (decision, linked) in evidence::packets(&db, &roots).await? {
                let mut item = Match {
                    decision,
                    opposing: vec![],
                    supporting: vec![],
                    verifications: vec![],
                    disputed: false,
                };
                if !linked {
                    packet.matches.push(item);
                    continue;
                }
                let r = &item.decision.record.reference;
                let walk = graph::traverse(&db, r, 16).await?;
                packet.partial |= walk.partial;
                let mut verifications = std::collections::BTreeSet::new();
                let mut links = BTreeMap::new();
                let mut refs = vec![];
                for edge in walk.edges.into_iter().filter(|edge| &edge.subject == r) {
                    let against = match edge.relation {
                        Relation::ContradictedBy => true,
                        Relation::VerifiedBy | Relation::SupportedBy => false,
                        _ => continue,
                    };
                    let key = (edge.object.address.id.clone(), edge.object.revision);
                    if edge.relation == Relation::VerifiedBy {
                        verifications.insert(key.clone());
                    }
                    links
                        .entry(key)
                        .and_modify(|flag| *flag |= against)
                        .or_insert_with(|| {
                            refs.push(edge.object);
                            against
                        });
                }
                let eligible = current(&db, scope, refs).await?;
                for (related, _) in evidence::packets(&db, &eligible).await? {
                    let object = &related.record.reference;
                    let key = (object.address.id.clone(), object.revision);
                    let against = links.remove(&key).ok_or(Error::Integrity)?;
                    let target = if against {
                        &mut item.opposing
                    } else if related.record.basis == crate::Basis::Observed
                        && verifications.contains(&key)
                    {
                        &mut item.verifications
                    } else {
                        &mut item.supporting
                    };
                    target.push(related);
                }
                packet.partial |= !links.is_empty();
                item.disputed = !item.opposing.is_empty();
                packet.matches.push(item);
            }
        }
        if let Some(generator) = generator {
            let inputs = packet
                .matches
                .iter()
                .flat_map(|m| {
                    std::iter::once(&m.decision)
                        .chain(&m.opposing)
                        .chain(&m.supporting)
                        .chain(&m.verifications)
                })
                .cloned()
                .collect::<Vec<_>>();
            if !inputs.is_empty() {
                let selected = match generator.generate(query, &inputs) {
                    Ok(spans) => spans,
                    Err(Error::Unavailable) => vec![],
                    Err(e) => return Err(e),
                };
                if selected.len() > inputs.len() {
                    return Err(Error::Integrity);
                }
                for span in selected {
                    let reason = inputs
                        .iter()
                        .map(|p| &p.reason)
                        .find(|r| matches!(r,Reason::Documented{citation,..} if *citation==span))
                        .ok_or(Error::Integrity)?;
                    packet.generated.push(reason.clone());
                }
            }
            let _guard = self.gate.lock().await;
            let db = self.connect().await?;
            if self.authorize(&db, a, scope, Rights::READ).await? != policy
                || version(&db, scope).await? != snapshot
            {
                return Err(Error::RefreshRequired);
            }
        }
        Ok(packet)
    }
}
