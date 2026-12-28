use crate::sql::{Connection, Value};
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

async fn excerpt(db: &Connection, span: &Span) -> Result<String> {
    let row = one(
        db,
        "SELECT body FROM sources WHERE scope=? AND id=? AND revision=?",
        span.source.key(),
    )
    .await?;
    checked_excerpt(db, span, row.get_value(0)?).await
}

pub(crate) async fn checked_excerpt(db: &Connection, span: &Span, body: Value) -> Result<String> {
    let Value::Blob(bytes) = body else {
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

/// Fetch bounded, same-scope revision pins in caller order. The last column
/// permits skipping a graph walk only for roots with no outgoing assertion.
/// It is never used to prove support, verification, or a lack of dissent.
pub(crate) async fn packets(db: &Connection, pins: &[Ref]) -> Result<Vec<(Packet, bool)>> {
    let Some(first) = pins.first() else {
        return Ok(vec![]);
    };
    let scope = &first.address.scope;
    if pins.len() > 16 || pins.iter().any(|r| r.address.scope != *scope) {
        return Err(Error::Integrity);
    }
    let slots = (0..pins.len())
        .map(|i| format!("({i},?,?)"))
        .collect::<Vec<_>>()
        .join(",");
    let mut args = Vec::with_capacity(pins.len() * 2 + 1);
    for r in pins {
        args.push(Value::from(r.address.id.as_str()));
        args.push(r.revision.into());
    }
    args.push(scope.as_str().into());
    let mut rows = db
        .query(
            format!(
                "WITH wanted(position,id,rev) AS (VALUES {slots})
        SELECT r.statement,r.author,r.recorded_at,r.effective_from,r.basis,
               s.origin,e.start_byte,e.end_byte,s.digest,
               CASE WHEN e.start_byte IS NOT NULL THEN s.body END, w.position,
               EXISTS(SELECT 1 FROM edges AS g INDEXED BY sqlite_autoindex_edges_1
                      WHERE g.scope=r.scope AND g.subject=r.id AND g.subject_rev=r.revision)
        FROM wanted AS w
        CROSS JOIN revisions AS r INDEXED BY sqlite_autoindex_revisions_1
          ON r.id=w.id AND r.revision=w.rev
        CROSS JOIN sources AS s INDEXED BY sqlite_autoindex_sources_1
          ON s.scope=r.scope AND s.id=r.id AND s.revision=r.revision
        LEFT JOIN evidence AS e INDEXED BY sqlite_autoindex_evidence_1
          ON e.scope=r.scope AND e.id=r.id AND e.revision=r.revision AND e.relation='motivated_by'
        WHERE r.scope=? ORDER BY w.position"
            ),
            args,
        )
        .await?;
    let mut packets = Vec::with_capacity(pins.len());
    for (i, r) in pins.iter().enumerate() {
        let row = rows.next().await?.ok_or(Error::NotFound)?;
        if row.get::<i64>(10)? != i as i64 {
            return Err(Error::NotFound);
        }
        let reason = if let Some(start) = row.get::<Option<i64>>(6)? {
            let end = row.get::<i64>(7)?;
            let citation = Span {
                source: r.clone(),
                digest: row.get(8)?,
                bytes: usize::try_from(start).map_err(|_| Error::Integrity)?
                    ..usize::try_from(end).map_err(|_| Error::Integrity)?,
            };
            Reason::Documented {
                quote: checked_excerpt(db, &citation, row.get_value(9)?).await?,
                citation,
            }
        } else {
            Reason::Unknown
        };
        let packet = Packet {
            record: history::decode_record(&row, r)?,
            origin: row.get(5)?,
            reason,
        };
        packets.push((packet, row.get::<i64>(11)? != 0));
    }
    Ok(packets)
}

pub(crate) async fn explain_pinned(db: &Connection, r: &Ref) -> Result<Packet> {
    packets(db, std::slice::from_ref(r))
        .await?
        .pop()
        .map(|(p, _)| p)
        .ok_or(Error::NotFound)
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
