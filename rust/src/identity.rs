use crate::sql::Connection;
use crate::{Engine, Error, Result};
use uuid::Uuid;

/// Minted by the trusted host only. Never deserialize an Actor from a request.
#[derive(Clone)]
pub struct Actor {
    pub(crate) session: Uuid,
    pub(crate) name: String,
}

/// Share may delegate reads only. Administration is scoped, never global.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Rights(i64);
impl Rights {
    pub const NONE: Self = Self(0);
    pub const READ: Self = Self(1);
    pub const WRITE: Self = Self(3);
    pub const SHARE: Self = Self(5);
    pub const ADMIN: Self = Self(15);
    fn includes(self, need: Self) -> bool {
        self.0 & need.0 == need.0
    }
}

impl Engine {
    /// Local root capability. Keep the Engine in the trusted application, never in a plugin's tool arguments.
    pub fn owner(&self) -> Actor {
        Actor {
            session: self.session,
            name: "owner".into(),
        }
    }
    /// Bind an already authenticated subject. This is not a sign-in operation.
    pub fn principal(&self, name: &str) -> Result<Actor> {
        if name.is_empty()
            || name.len() > 128
            || name == "owner"
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        {
            return Err(Error::Invalid("invalid principal"));
        }
        Ok(Actor {
            session: self.session,
            name: name.into(),
        })
    }
    async fn rights(&self, db: &Connection, actor: &Actor, scope: &str) -> Result<(Rights, i64)> {
        if actor.session != self.session {
            return Err(Error::NotFound);
        }
        if actor.name == "owner" {
            return Ok((Rights::ADMIN, 0));
        }
        let mut rows = db
            .query(
                "SELECT rights,generation FROM grants WHERE scope=? AND principal=?",
                (scope, actor.name.as_str()),
            )
            .await?;
        match rows.next().await? {
            None => Ok((Rights::NONE, 0)),
            Some(row) => Ok((Rights(row.get(0)?), row.get(1)?)),
        }
    }
    pub(crate) async fn authorize(
        &self,
        db: &Connection,
        actor: &Actor,
        scope: &str,
        need: Rights,
    ) -> Result<i64> {
        let (rights, generation) = self.rights(db, actor, scope).await?;
        if !rights.includes(need) {
            return Err(Error::NotFound);
        }
        Ok(generation)
    }
    /// Verify launch-time access without a synthetic search. Every operation still
    /// checks the current policy; this does not issue a reusable authorization.
    pub async fn check_access(&self, actor: &Actor, scope: &str, need: Rights) -> Result<()> {
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        self.authorize(&db, actor, scope, need).await.map(|_| ())
    }
    pub async fn set_grant(
        &self,
        actor: &Actor,
        scope: &str,
        target: &Actor,
        new: Rights,
    ) -> Result<()> {
        self.change_grant(actor, scope, target, None, new)
            .await
            .map(|_| ())
    }

    /// Update this owner's grant only if no intervening change was made.
    /// A missing grant has generation zero. Returns the committed generation.
    ///
    /// # Errors
    /// A stale review returns `Conflict`; only a host-owned actor may use this operation.
    pub async fn set_grant_if_current(
        &self,
        owner: &Actor,
        scope: &str,
        target: &Actor,
        expected: i64,
        new: Rights,
    ) -> Result<i64> {
        if owner.session != self.session || owner.name != "owner" || target.session != self.session
        {
            return Err(Error::NotFound);
        }
        self.change_grant(owner, scope, target, Some(expected), new)
            .await
    }

    async fn change_grant(
        &self,
        actor: &Actor,
        scope: &str,
        target: &Actor,
        expected: Option<i64>,
        new: Rights,
    ) -> Result<i64> {
        if scope.trim().is_empty()
            || scope.len() > 256
            || scope.contains('\0')
            || target.name == "owner"
            || target.name == actor.name
        {
            return Err(Error::NotFound);
        }
        let _guard = self.gate.lock().await;
        let db = self.connect().await?;
        let tx = db.transaction().await?;
        let (by, _) = self.rights(&tx, actor, scope).await?;
        let (old, generation) = self.rights(&tx, target, scope).await?;
        let can_share =
            by.includes(Rights::SHARE) && Rights::READ.includes(old) && Rights::READ.includes(new);
        if !(by.includes(Rights::ADMIN) || can_share) {
            return Err(Error::NotFound);
        }
        if expected.is_some_and(|v| v != generation) {
            return Err(Error::Conflict);
        }
        let mut committed = generation;
        if old != new {
            committed = generation.checked_add(1).ok_or(Error::Integrity)?;
            self.invalidate(scope);
            if !new.includes(Rights::WRITE) {
                tx.execute(
                    "DELETE FROM capture_policy WHERE scope=? AND actor=?",
                    (scope, target.name.as_str()),
                )
                .await?;
            }
            tx.execute(
                "INSERT INTO grants(scope, principal, rights, generation)
            VALUES(?,?,?,?)
            ON CONFLICT(scope, principal)
            DO UPDATE SET rights=excluded.rights, generation=excluded.generation",
                (scope, target.name.as_str(), new.0, committed),
            )
            .await?;
        }
        tx.commit().await.map_err(|_| Error::OutcomeUnknown)?;
        Ok(committed)
    }
}
