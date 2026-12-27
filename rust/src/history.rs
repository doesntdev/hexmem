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

pub(crate) async fn resolve(db: &Connection, address: &Address, when: AsOf) -> Result<Ref> {
    let key = (address.scope.as_str(), address.id.as_str());
    let row = match when {
        AsOf::Current => {
            one(
                db,
                "SELECT revision FROM live_heads WHERE scope=? AND id=?",
                key,
            )
            .await?
        }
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
            FROM revisions
            WHERE scope=? AND id=? AND revision=?",
        r.key(),
    )
    .await?;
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
