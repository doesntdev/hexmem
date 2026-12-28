use crate::sql::Connection;
use crate::{Address, Error, Record, Ref, Result, store::one};
use std::time::{SystemTime, UNIX_EPOCH};

/// A correction supersedes earlier revisions from its effective time onward.
#[derive(Clone, Copy, Debug)]
pub enum AsOf {
    Current,
    At { effective: i64, known: i64 },
}

pub(crate) fn now() -> Result<i64> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| Error::Clock)?;
    i64::try_from(now.as_micros()).map_err(|_| Error::Clock)
}
pub(crate) async fn tick(db: &Connection) -> Result<i64> {
    let now = now()?;
    let old = one(db, "SELECT tick FROM revision_clock WHERE singleton=1", ())
        .await?
        .get::<i64>(0)?;
    let next = now.max(old.checked_add(1).ok_or(Error::Clock)?);
    db.execute("UPDATE revision_clock SET tick=? WHERE singleton=1", [next])
        .await?;
    Ok(next)
}

// Same visibility predicate as live_heads (010_withdrawal.sql). Turso 0.8.4 scans
// the entire view inside joins. Use the composite PK on the underlying table.
pub(crate) const LIVE: &str = "(h.expire_at IS NULL OR h.expire_at>unixepoch('now'))";

pub(crate) async fn current(db: &Connection, address: &Address) -> Result<(Ref, Option<i64>)> {
    let row = one(
        db,
        &format!(
            "SELECT h.revision,h.expire_at FROM heads AS h INDEXED BY sqlite_autoindex_heads_1
                  WHERE h.scope=? AND h.id=? AND {LIVE}"
        ),
        (address.scope.as_str(), address.id.as_str()),
    )
    .await?;
    Ok((
        Ref {
            address: address.clone(),
            revision: row.get(0)?,
        },
        row.get(1)?,
    ))
}

pub(crate) async fn resolve(db: &Connection, address: &Address, when: AsOf) -> Result<Ref> {
    let key = (address.scope.as_str(), address.id.as_str());
    let row = match when {
        AsOf::Current => return Ok(current(db, address).await?.0),
        AsOf::At { effective, known } => {
            one(
                db,
                "SELECT revision
            FROM revisions
            WHERE scope=? AND id=? AND effective_from<=? AND recorded_at<=?
            ORDER BY revision DESC LIMIT 1",
                (key.0, key.1, effective, known),
            )
            .await?
        }
    };
    Ok(Ref {
        address: address.clone(),
        revision: row.get(0)?,
    })
}

pub(crate) async fn record(db: &Connection, r: &Ref) -> Result<Record> {
    let row = one(
        db,
        "SELECT statement, author, recorded_at, effective_from, basis
            FROM revisions INDEXED BY sqlite_autoindex_revisions_1
            WHERE scope=? AND id=? AND revision=?",
        r.key(),
    )
    .await?;
    decode_record(&row, r)
}

/// Common projection of the first five columns for both record readers.
pub(crate) fn decode_record(row: &crate::sql::Row, r: &Ref) -> Result<Record> {
    Ok(Record {
        basis: serde_json::from_value(serde_json::Value::String(row.get(4)?))
            .map_err(|_| Error::Integrity)?,
        reference: r.clone(),
        statement: row.get(0)?,
        author: row.get(1)?,
        recorded_at: row.get(2)?,
        effective_from: row.get(3)?,
    })
}
