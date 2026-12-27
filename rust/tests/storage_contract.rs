mod support;
use hexmem::{
    Config, Engine, Error, Result,
    sql::{Database, Provider, Session, SqlFuture, Stream, Turso, Value},
};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use support::{decision, open};

// Test-only adapter: forward to real Turso but fail the next transactional outbox append.
struct Intercept(Arc<AtomicBool>);
struct Observed(Box<dyn Database>, Arc<AtomicBool>);
struct Channel(Box<dyn Session>, Arc<AtomicBool>);
impl Provider for Intercept {
    fn open<'a>(&'a self, path: &'a Path) -> SqlFuture<'a, Box<dyn Database>> {
        Box::pin(async move {
            let inner = Turso.open(path).await?;
            Ok(Box::new(Observed(inner, self.0.clone())) as Box<dyn Database>)
        })
    }
}
impl Database for Observed {
    fn connect(&self) -> Result<Box<dyn Session>> {
        Ok(Box::new(Channel(self.0.connect()?, self.1.clone())))
    }
}
impl Session for Channel {
    fn execute<'a>(&'a self, sql: &'a str, values: Vec<Value>) -> SqlFuture<'a, u64> {
        if sql.contains("INSERT INTO outbox") && self.1.swap(false, Ordering::SeqCst) {
            return Box::pin(async { Err(Error::Unavailable) });
        }
        self.0.execute(sql, values)
    }
    fn batch<'a>(&'a self, sql: &'a str) -> SqlFuture<'a, ()> {
        self.0.batch(sql)
    }
    fn query<'a>(&'a self, sql: &'a str, values: Vec<Value>) -> SqlFuture<'a, Box<dyn Stream>> {
        self.0.query(sql, values)
    }
}
#[tokio::test]
async fn configured_sql_adapter_controls_the_atomic_write_and_rolls_back_on_failure() {
    let d = tempfile::tempdir().unwrap();
    let flag = Arc::new(AtomicBool::new(true));
    let e = Engine::open(Config::new(d.path().join("private")).with_sql(Intercept(flag.clone())))
        .await
        .unwrap();
    let a = e.owner();
    assert!(matches!(
        e.remember(&a, decision()).await,
        Err(Error::Unavailable)
    ));
    assert!(!flag.load(Ordering::SeqCst));
    assert!(
        e.search(&a, "hexmem", "storage")
            .await
            .unwrap()
            .hits
            .is_empty()
    );
    assert!(e.jobs(&a, "hexmem").await.unwrap().is_empty());
    let saved = e.remember(&a, decision()).await.unwrap();
    drop(e);
    let e = open(&d).await;
    assert_eq!(
        e.search(&e.owner(), "hexmem", "storage")
            .await
            .unwrap()
            .hits,
        [saved.reference]
    );
}
