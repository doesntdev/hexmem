//! Online replacement: reconcile against current heads before changing the active pointer.
use crate::{
    Actor, Address, Embedding, Engine, Error, Generation, Ref, Result, Rights, Space, lexical,
    vector,
};
use serde::Serialize;
use uuid::Uuid;

#[derive(Serialize)]
pub struct Staging {
    pub generation: Generation,
    pub written: usize,
    pub more: bool,
}

impl Engine {
    /// A durable work set is the difference between the scoped heads and checked sidecars.
    /// Reading another slice after a crash or concurrent edit cannot advance a blind offset.
    pub async fn stage_index(
        &self,
        a: &Actor,
        scope: &str,
        model: &dyn Embedding,
        limit: usize,
    ) -> Result<Staging> {
        if !(1..=128).contains(&limit) {
            return Err(Error::Invalid("invalid batch size"));
        }
        let space = model.space();
        let (g, work, policy, more) = {
            let _guard = self.gate.lock().await;
            let db = self.connect().await?;
            let policy = self.authorize(&db, a, scope, Rights::ADMIN).await?;
            let g = match vector::generation(&db, scope, "building").await? {
                Some(g) if g.space == space => g,
                Some(_) => return Err(Error::Conflict),
                None => {
                    let id = Uuid::new_v4().to_string();
                    db.execute(
                        "INSERT INTO spaces(scope,generation,spec,status) VALUES(?,?,?,'building')",
                        (scope, id.as_str(), space.spec()?),
                    )
                    .await?;
                    Generation {
                        scope: scope.into(),
                        id,
                        space,
                    }
                }
            };
            let mut rows=db.query("SELECT h.id,h.revision,r.statement FROM live_heads h JOIN revisions r
                ON r.scope=h.scope AND r.id=h.id AND r.revision=h.revision
                LEFT JOIN vector_records v ON v.scope=h.scope AND v.id=h.id AND v.revision=h.revision AND v.generation=?
                WHERE h.scope=? AND v.id IS NULL ORDER BY h.id LIMIT ?",(g.id.as_str(),scope,(limit+1) as i64)).await?;
            let mut work = Vec::new();
            let mut more = false;
            while let Some(row) = rows.next().await? {
                if work.len() == limit {
                    more = true;
                    break;
                }
                work.push((
                    Ref {
                        address: Address {
                            scope: scope.into(),
                            id: row.get(0)?,
                        },
                        revision: row.get(1)?,
                    },
                    row.get::<String>(2)?,
                ));
            }
            (g, work, policy, more)
        };
        let mut written = 0;
        for (r, text) in work {
            let values = model.embed(&text)?;
            let _guard = self.gate.lock().await;
            let db = self.connect().await?;
            if self.authorize(&db, a, scope, Rights::ADMIN).await? != policy
                || vector::generation(&db, scope, "building").await?.as_ref() != Some(&g)
            {
                return Err(Error::Conflict);
            }
            let prepared = vector::prepare(&db, &self.root, &g, &r, values).await?;
            vector::publish(&db, &g, &r, prepared).await?;
            written += 1;
        }
        Ok(Staging {
            generation: g,
            written,
            more,
        })
    }

    /// Never retire an active generation for a partial or damaged replacement.
    pub async fn activate_index(
        &self,
        a: &Actor,
        scope: &str,
        space: &Space,
    ) -> Result<Generation> {
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        self.authorize(&db, a, scope, Rights::ADMIN).await?;
        let g = vector::generation(&db, scope, "building")
            .await?
            .ok_or(Error::NotFound)?;
        if &g.space != space {
            return Err(Error::Conflict);
        }
        let mut rows=db.query("SELECT h.id,v.blob_id,v.digest FROM live_heads h LEFT JOIN vector_records v
            ON v.scope=h.scope AND v.id=h.id AND v.revision=h.revision AND v.generation=? WHERE h.scope=?",(g.id.as_str(),scope)).await?;
        while let Some(row) = rows.next().await? {
            let blob = row.get::<Option<String>>(1)?.ok_or(Error::Conflict)?;
            if vector::read(&self.root, &blob, &row.get::<String>(2)?, space).is_err() {
                drop(rows);
                db.execute(
                    "DELETE FROM vector_records WHERE scope=? AND generation=? AND id=?",
                    (scope, g.id.as_str(), row.get::<String>(0)?),
                )
                .await?;
                return Err(Error::Integrity);
            }
        }
        drop(rows);
        let tx = db.transaction().await?;
        // Remove staging entries no longer present in the authoritative set.
        tx.execute("DELETE FROM vector_records WHERE scope=? AND generation=? AND NOT EXISTS
          (SELECT 1 FROM live_heads h WHERE h.scope=vector_records.scope AND h.id=vector_records.id AND h.revision=vector_records.revision)",(scope,g.id.as_str())).await?;
        tx.execute(
            "UPDATE spaces SET status='retired' WHERE scope=? AND status='active'",
            [scope],
        )
        .await?;
        if tx.execute("UPDATE spaces SET status='active' WHERE scope=? AND generation=? AND status='building'",(scope,g.id.as_str())).await?!=1{return Err(Error::Conflict)}
        tx.execute("DELETE FROM projection_gaps WHERE scope=?", [scope])
            .await?;
        tx.execute("INSERT INTO projection_gaps(scope,id,revision) SELECT h.scope,h.id,h.revision FROM heads h
            LEFT JOIN vector_records v ON h.scope=v.scope AND h.id=v.id AND h.revision=v.revision AND v.generation=?
            WHERE h.scope=? AND v.id IS NULL",(g.id.as_str(),scope)).await?;
        tx.execute("UPDATE outbox SET state='done',claim_id=NULL WHERE scope=? AND state IN ('pending','failed','claimed')
            AND NOT EXISTS (SELECT 1 FROM projection_gaps p WHERE p.scope=outbox.scope AND p.id=outbox.id)",[scope]).await?;
        lexical::bump(&tx, scope).await?;
        tx.execute(
            "UPDATE vector_records SET sealed=1 WHERE scope=? AND generation=?",
            (scope, g.id.as_str()),
        )
        .await?;
        self.segments.reset();
        self.invalidate(scope);
        tx.commit().await.map_err(|_| Error::OutcomeUnknown)?;
        Ok(g)
    }
}
