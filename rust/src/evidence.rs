use crate::sql::Connection;
use crate::{
    Actor, Engine, Error, Packet, Reason, Ref, Result, Rights, Span, history,
    store::{digest, one},
};

async fn citation(db: &Connection, r: &Ref) -> Result<Option<Span>> {
    let mut rows = db
        .query(
            "SELECT start_byte, end_byte
            FROM evidence
            WHERE scope=? AND id=? AND revision=? AND relation='motivated_by'",
            r.key(),
        )
        .await?;
    let Some(row) = rows.next().await? else {
        return Ok(None);
    };
    drop(rows);
    let start = usize::try_from(row.get::<i64>(0)?).map_err(|_| Error::Integrity)?;
    let end = usize::try_from(row.get::<i64>(1)?).map_err(|_| Error::Integrity)?;
    let source = one(
        db,
        "SELECT digest FROM sources WHERE scope=? AND id=? AND revision=?",
        r.key(),
    )
    .await?;
    Ok(Some(Span {
        source: r.clone(),
        digest: source.get(0)?,
        bytes: start..end,
    }))
}

pub(crate) async fn excerpt(db: &Connection, span: &Span) -> Result<String> {
    let row = one(
        db,
        "SELECT body FROM sources WHERE scope=? AND id=? AND revision=?",
        span.source.key(),
    )
    .await?;
    let crate::sql::Value::Blob(bytes) = row.get_value(0)? else {
        return Err(Error::Integrity);
    };
    let bytes = crate::archive::decode(db, span.source.key(), bytes).await?;
    if digest(&bytes) != span.digest || span.bytes.is_empty() {
        return Err(Error::Integrity);
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| Error::Integrity)?;
    Ok(text
        .get(span.bytes.clone())
        .ok_or(Error::Integrity)?
        .to_owned())
}

pub(crate) async fn explain_pinned(db: &Connection, r: &Ref) -> Result<Packet> {
    let record = history::record(db, r).await?;
    let row = one(
        db,
        "SELECT origin FROM sources WHERE scope=? AND id=? AND revision=?",
        r.key(),
    )
    .await?;
    let reason = match citation(db, r).await? {
        None => Reason::Unknown,
        Some(citation) => Reason::Documented {
            quote: excerpt(db, &citation).await?,
            citation,
        },
    };
    Ok(Packet {
        record,
        origin: row.get(0)?,
        reason,
    })
}

impl Engine {
    /// Return only a rationale explicitly cited on this revision.
    pub async fn explain(&self, actor: &Actor, r: &Ref) -> Result<Packet> {
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        self.authorize(&db, actor, &r.address.scope, Rights::READ)
            .await?;
        explain_pinned(&db, r).await
    }
    /// Verify both the saved range and original source digest on every inspection.
    pub async fn inspect(&self, actor: &Actor, span: &Span) -> Result<Vec<u8>> {
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        self.authorize(&db, actor, &span.source.address.scope, Rights::READ)
            .await?;
        let stored = citation(&db, &span.source).await?;
        if stored.as_ref() != Some(span) && !crate::passages::issued(&db, span).await? {
            return Err(if stored.is_some() {
                Error::Integrity
            } else {
                Error::NotFound
            });
        }
        Ok(excerpt(&db, span).await?.into_bytes())
    }
}
