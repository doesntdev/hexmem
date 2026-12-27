//! Private-root SQLite-compatible storage port. Drivers are trusted host code, not
//! agent tools. They must honor positional bindings, per-session transactions and
//! rollback on disconnect; no uncommitted connection may return to a pool.
use crate::{Error, Result};
use std::{path::Path, pin::Pin};

pub type SqlFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T>> + Send + 'a>>;
pub trait Provider: Send + Sync {
    fn open<'a>(&'a self, path: &'a Path) -> SqlFuture<'a, Box<dyn Database>>;
}
pub trait Database: Send + Sync {
    /// A fresh session for one isolated operation, including all statements in a transaction.
    fn connect(&self) -> Result<Box<dyn Session>>;
}
pub trait Session: Send + Sync {
    fn execute<'a>(&'a self, sql: &'a str, values: Vec<Value>) -> SqlFuture<'a, u64>;
    fn batch<'a>(&'a self, sql: &'a str) -> SqlFuture<'a, ()>;
    fn query<'a>(&'a self, sql: &'a str, values: Vec<Value>) -> SqlFuture<'a, Box<dyn Stream>>;
}
pub trait Stream: Send {
    fn next(&mut self) -> SqlFuture<'_, Option<Row>>;
}
#[derive(Debug, Clone)]
pub enum Value {
    Text(String),
    Integer(i64),
    Blob(Vec<u8>),
    Real(f64),
    Null,
}
pub struct Row(pub Vec<Value>);

/// Default embedded SQL adapter. No provider handles escape this module.
#[derive(Default)]
pub struct Turso;
struct Embedded(turso::Database);
struct Local(turso::Connection);
struct Results(turso::Rows);
impl Provider for Turso {
    fn open<'a>(&'a self, path: &'a Path) -> SqlFuture<'a, Box<dyn Database>> {
        Box::pin(async move {
            let path = path.to_str().ok_or(Error::Invalid("expected UTF-8 path"))?;
            let db = turso::Builder::new_local(path).build().await?;
            Ok(Box::new(Embedded(db)) as Box<dyn Database>)
        })
    }
}
impl Database for Embedded {
    fn connect(&self) -> Result<Box<dyn Session>> {
        Ok(Box::new(Local(self.0.connect()?)))
    }
}
fn bind(values: Vec<Value>) -> Vec<turso::Value> {
    values
        .into_iter()
        .map(|v| match v {
            Value::Text(x) => turso::Value::Text(x),
            Value::Integer(x) => turso::Value::Integer(x),
            Value::Real(x) => turso::Value::Real(x),
            Value::Blob(x) => turso::Value::Blob(x),
            Value::Null => turso::Value::Null,
        })
        .collect()
}
impl Session for Local {
    fn execute<'a>(&'a self, sql: &'a str, values: Vec<Value>) -> SqlFuture<'a, u64> {
        Box::pin(async move { Ok(self.0.execute(sql, bind(values)).await?) })
    }
    fn batch<'a>(&'a self, sql: &'a str) -> SqlFuture<'a, ()> {
        Box::pin(async move { Ok(self.0.execute_batch(sql).await?) })
    }
    fn query<'a>(&'a self, sql: &'a str, values: Vec<Value>) -> SqlFuture<'a, Box<dyn Stream>> {
        Box::pin(async move {
            Ok(Box::new(Results(self.0.query(sql, bind(values)).await?)) as Box<dyn Stream>)
        })
    }
}
impl Stream for Results {
    fn next(&mut self) -> SqlFuture<'_, Option<Row>> {
        Box::pin(async move {
            let Some(row) = self.0.next().await? else {
                return Ok(None);
            };
            let mut values = Vec::with_capacity(row.column_count());
            for i in 0..row.column_count() {
                values.push(match row.get_value(i)? {
                    turso::Value::Text(x) => Value::Text(x),
                    turso::Value::Integer(x) => Value::Integer(x),
                    turso::Value::Real(x) => Value::Real(x),
                    turso::Value::Blob(x) => Value::Blob(x),
                    turso::Value::Null => Value::Null,
                });
            }
            Ok(Some(Row(values)))
        })
    }
}

impl From<turso::Error> for Error {
    fn from(e: turso::Error) -> Self {
        Self::Storage(Box::new(e))
    }
}
impl From<i64> for Value {
    fn from(i: i64) -> Self {
        Self::Integer(i)
    }
}
impl From<String> for Value {
    fn from(s: String) -> Self {
        Self::Text(s)
    }
}
impl From<&str> for Value {
    fn from(s: &str) -> Self {
        Self::Text(s.into())
    }
}
impl From<Vec<u8>> for Value {
    fn from(v: Vec<u8>) -> Self {
        Self::Blob(v)
    }
}
impl From<&[u8]> for Value {
    fn from(v: &[u8]) -> Self {
        Self::Blob(v.to_vec())
    }
}
impl<T: Into<Value>> From<Option<T>> for Value {
    fn from(v: Option<T>) -> Self {
        v.map_or(Self::Null, Into::into)
    }
}

pub(crate) trait Field: Sized {
    fn decode(value: &Value) -> Result<Self>;
}
impl Field for i64 {
    fn decode(value: &Value) -> Result<Self> {
        match value {
            Value::Integer(n) => Ok(*n),
            _ => Err(Error::Integrity),
        }
    }
}
impl Field for String {
    fn decode(value: &Value) -> Result<Self> {
        match value {
            Value::Text(s) => Ok(s.clone()),
            _ => Err(Error::Integrity),
        }
    }
}
impl<T: Field> Field for Option<T> {
    fn decode(v: &Value) -> Result<Self> {
        match v {
            Value::Null => Ok(None),
            _ => Ok(Some(T::decode(v)?)),
        }
    }
}
impl Row {
    pub(crate) fn get<T: Field>(&self, i: usize) -> Result<T> {
        T::decode(self.0.get(i).ok_or(Error::Integrity)?)
    }
    pub(crate) fn get_value(&self, i: usize) -> Result<Value> {
        self.0.get(i).cloned().ok_or(Error::Integrity)
    }
}

pub(crate) trait IntoParams {
    fn values(self) -> Vec<Value>;
}
impl IntoParams for () {
    fn values(self) -> Vec<Value> {
        Vec::new()
    }
}
impl<T: Into<Value>> IntoParams for Vec<T> {
    fn values(self) -> Vec<Value> {
        self.into_iter().map(Into::into).collect()
    }
}
impl<T: Into<Value>, const N: usize> IntoParams for [T; N] {
    fn values(self) -> Vec<Value> {
        self.into_iter().map(Into::into).collect()
    }
}
macro_rules! positional {
    ($($t:ident:$idx:tt),+) => {
        impl<$($t:Into<Value>),+> IntoParams for ($($t,)+){fn values(self)->Vec<Value>{vec![$(self.$idx.into()),+]}}
    };
}
positional!(A:0,B:1);
positional!(A:0,B:1,C:2);
positional!(A:0,B:1,C:2,D:3);
positional!(A:0,B:1,C:2,D:3,E:4);
positional!(A:0,B:1,C:2,D:3,E:4,F:5);
positional!(A:0,B:1,C:2,D:3,E:4,F:5,G:6);
positional!(A:0,B:1,C:2,D:3,E:4,F:5,G:6,H:7);

pub(crate) struct Connection(pub Box<dyn Session>);
impl Connection {
    pub async fn query(
        &self,
        sql: impl AsRef<str>,
        args: impl IntoParams,
    ) -> Result<Box<dyn Stream>> {
        self.0.query(sql.as_ref(), args.values()).await
    }
    pub async fn execute(&self, sql: impl AsRef<str>, args: impl IntoParams) -> Result<u64> {
        self.0.execute(sql.as_ref(), args.values()).await
    }
    pub async fn execute_batch(&self, sql: &str) -> Result<()> {
        self.0.batch(sql).await
    }
    pub async fn transaction(self) -> Result<Transaction> {
        self.execute("BEGIN", ()).await?;
        Ok(Transaction(self))
    }
}
/// Consumes the whole private connection: cancellation cannot hand a live transaction to a later caller.
pub(crate) struct Transaction(Connection);
impl std::ops::Deref for Transaction {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        &self.0
    }
}
impl Transaction {
    pub async fn commit(self) -> Result<()> {
        self.execute("COMMIT", ()).await?;
        Ok(())
    }
    pub async fn rollback(self) -> Result<()> {
        self.execute("ROLLBACK", ()).await?;
        Ok(())
    }
}
