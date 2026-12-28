//! Expiry affects current retrieval. Withdrawal removes every revision and denies key replay.
use crate::sql::Connection;
use crate::{
    Actor, Engine, Error, Ref, Result, Rights, history, lexical,
    store::{digest, one},
    vector,
};
use serde::{Deserialize, Serialize};

/// Optional UTC Unix second boundaries. Clearing both restores normal ranking.
#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Retention {
    pub cool_at: Option<i64>,
    pub expire_at: Option<i64>,
}
#[derive(Serialize, Debug)]
pub struct Withdrawal {
    pub reference: Ref,
    pub pending_files: i64,
    pub retained_references: i64,
}

fn fingerprint(actor: &str, key: &str) -> String {
    digest(format!("{actor}\0{key}").as_bytes())
}
pub(crate) async fn check_key(
    db: &Connection,
    scope: &str,
    kind: &str,
    actor: &str,
    key: &str,
) -> Result<()> {
    if db
        .query(
            "SELECT 1 FROM withdrawn_keys WHERE scope=? AND kind=? AND fingerprint=?",
            (scope, kind, fingerprint(actor, key)),
        )
        .await?
        .next()
        .await?
        .is_some()
    {
        return Err(Error::NotFound);
    }
    Ok(())
}
async fn deny_keys(db: &Connection, scope: &str, kind: &str, id: &str) -> Result<()> {
    let sql = if kind == "event" {
        "SELECT actor,request_key FROM source_events WHERE scope=? AND id=?"
    } else {
        "SELECT actor,request_key FROM receipts WHERE scope=? AND id=?"
    };
    let mut rows = db.query(sql, (scope, id)).await?;
    let mut keys = vec![];
    while let Some(row) = rows.next().await? {
        keys.push(fingerprint(&row.get::<String>(0)?, &row.get::<String>(1)?))
    }
    drop(rows);
    for key in keys {
        db.execute("INSERT INTO withdrawn_keys(scope,kind,fingerprint) VALUES(?,?,?) ON CONFLICT DO NOTHING",(scope,kind,key)).await?;
    }
    Ok(())
}

async fn detach_event(db: &Connection, scope: &str, id: &str) -> Result<i64> {
    let Some(row) = db
        .query(
            "SELECT event FROM accepted WHERE scope=? AND memory=?",
            (scope, id),
        )
        .await?
        .next()
        .await?
    else {
        return Ok(0);
    };
    let event = row.get::<String>(0)?;
    let count = one(
        db,
        "SELECT count(*) FROM accepted WHERE scope=? AND event=? AND memory<>?",
        (scope, event.as_str(), id),
    )
    .await?
    .get(0)?;
    // Independent accepted siblings keep only their own pinned evidence access.
    deny_keys(db, scope, "event", &event).await?;
    db.execute(
        "DELETE FROM archive_blocks WHERE scope=? AND id=? AND revision=0",
        (scope, event.as_str()),
    )
    .await?;
    db.execute(
        "DELETE FROM accepted WHERE scope=? AND event=?",
        (scope, event.as_str()),
    )
    .await?;
    db.execute(
        "DELETE FROM source_events WHERE scope=? AND id=?",
        (scope, event.as_str()),
    )
    .await?;
    Ok(count)
}
impl Engine {
    pub async fn set_retention(&self, a: &Actor, r: &Ref, policy: Retention) -> Result<()> {
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        let tx = db.transaction().await?;
        let (scope, id, rev) = r.key();
        self.authorize(&tx, a, scope, Rights::ADMIN).await?;
        if tx
            .execute(
                "UPDATE heads SET cool_at=?,expire_at=? WHERE scope=? AND id=? AND revision=?",
                (policy.cool_at, policy.expire_at, scope, id, rev),
            )
            .await?
            != 1
        {
            return Err(Error::Conflict);
        }
        let missing = tx
            .query(
                "SELECT 1 FROM projection_gaps WHERE scope=? AND id=? AND revision=?",
                r.key(),
            )
            .await?
            .next()
            .await?
            .is_some();
        if missing {
            crate::vector::missing(&tx, r).await?;
        }
        lexical::bump(&tx, scope).await?;
        self.segments.changed(r);
        self.invalidate(scope);
        tx.commit().await.map_err(|_| Error::OutcomeUnknown)?;
        if missing {
            self.events.send_replace(());
        }
        Ok(())
    }
    /// A caller needs scope administration or ownership of the entire revision chain.
    pub async fn forget(&self, a: &Actor, r: &Ref) -> Result<Withdrawal> {
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        let tx = db.transaction().await?;
        let (scope, id, rev) = r.key();
        self.authorize(&tx, a, scope, Rights::WRITE).await?;
        let admin = match self.authorize(&tx, a, scope, Rights::ADMIN).await {
            Ok(_) => true,
            Err(Error::NotFound) => false,
            Err(e) => return Err(e),
        };
        if let Some(row)=tx.query("SELECT retained FROM tombstones WHERE scope=? AND id=? AND revision=? AND requester=?",(scope,id,rev,a.name.as_str())).await?.next().await?{
            let pending_files=one(&tx,"SELECT count(*) FROM purge_files WHERE scope=? AND id=?",(scope,id)).await?.get(0)?;
            return Ok(Withdrawal{reference:r.clone(),pending_files,retained_references:row.get(0)?})
        }
        if !admin
            && tx
                .query(
                    "SELECT 1 FROM revisions WHERE scope=? AND id=? AND author<>? LIMIT 1",
                    (scope, id, a.name.as_str()),
                )
                .await?
                .next()
                .await?
                .is_some()
        {
            return Err(Error::NotFound);
        }
        let head = one(
            &tx,
            "SELECT revision FROM heads WHERE scope=? AND id=?",
            (scope, id),
        )
        .await?
        .get::<i64>(0)?;
        if head != rev {
            return Err(Error::Conflict);
        }
        self.segments.reset();
        let retained_references = detach_event(&tx, scope, id).await?;
        deny_keys(&tx, scope, "memory", id).await?;
        let tick = history::tick(&tx).await?;
        tx.execute(
            "INSERT INTO tombstones(scope,id,revision,withdrawn,retained,requester) VALUES(?,?,?,?,?,?)",
            (scope, id, rev, tick, retained_references,a.name.as_str()),
        )
        .await?;
        tx.execute("INSERT INTO purge_files(scope,id,blob_id) SELECT scope,id,blob_id FROM vector_files WHERE scope=? AND id=?",(scope,id)).await?;
        let pending_files = one(
            &tx,
            "SELECT count(*) FROM purge_files WHERE scope=? AND id=?",
            (scope, id),
        )
        .await?
        .get(0)?;
        tx.execute(
            "DELETE FROM edges WHERE scope=? AND (subject=? OR object_id=?)",
            (scope, id, id),
        )
        .await?;
        for table in [
            "projection_gaps",
            "outbox",
            "receipts",
            "terms",
            "aliases",
            "vector_records",
            "vector_files",
            "evidence",
            "passage_terms",
            "passage_catalog",
            "archive_blocks",
            "sources",
            "heads",
            "revisions",
        ] {
            tx.execute(
                format!("DELETE FROM {table} WHERE scope=? AND id=?"),
                (scope, id),
            )
            .await?;
        }
        lexical::bump(&tx, scope).await?;
        self.invalidate(scope);
        tx.commit().await.map_err(|_| Error::OutcomeUnknown)?;
        self.progress.send_replace(());
        Ok(Withdrawal {
            reference: r.clone(),
            pending_files,
            retained_references,
        })
    }
    /// Idempotent file cleanup. A crash after unlink but before acknowledgment is safe.
    pub async fn purge(&self, a: &Actor, scope: &str, limit: usize) -> Result<usize> {
        if !(1..=1024).contains(&limit) {
            return Err(Error::Invalid("invalid purge batch size"));
        }
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        self.authorize(&db, a, scope, Rights::ADMIN).await?;
        let mut rows = db
            .query(
                "SELECT id,blob_id FROM purge_files WHERE scope=? LIMIT ?",
                (scope, limit as i64),
            )
            .await?;
        let mut batch = vec![];
        while let Some(row) = rows.next().await? {
            batch.push((row.get::<String>(0)?, row.get::<String>(1)?))
        }
        drop(rows);
        for (id, blob) in &batch {
            let path = vector::path_for(&self.root, blob)?;
            if let Err(e) = std::fs::remove_file(&path)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                return Err(e.into());
            }
            #[cfg(unix)]
            std::fs::File::open(self.root.join("vectors"))?.sync_all()?;
            db.execute(
                "DELETE FROM purge_files WHERE scope=? AND id=? AND blob_id=?",
                (scope, id.as_str(), blob.as_str()),
            )
            .await?;
        }
        Ok(batch.len())
    }
}
