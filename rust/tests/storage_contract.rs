mod support;
use hexmem::{
    Config, Engine, Error, Result,
    sql::{Database, Provider, Session, SqlFuture, Stream, Turso, Value},
};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
};
use support::{decision, open};

// Test-only adapter: forward to real Turso but fail the next transactional outbox append.
struct Intercept(Arc<AtomicU8>);
struct Observed(Box<dyn Database>, Arc<AtomicU8>);
struct Channel(Box<dyn Session>, Arc<AtomicU8>);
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
        let fail = self.1.load(Ordering::SeqCst);
        if fail == 2 && sql == "COMMIT" {
            self.1.store(0, Ordering::SeqCst);
            return Box::pin(async move {
                self.0.execute(sql, values).await?;
                Err(Error::Unavailable)
            });
        }
        if (fail == 1 && sql.contains("INSERT INTO outbox"))
            || (fail == 3 && sql.contains("INSERT INTO vector_records"))
        {
            self.1.store(0, Ordering::SeqCst);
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
    let flag = Arc::new(AtomicU8::new(1));
    let e = Engine::open(Config::new(d.path().join("private")).with_sql(Intercept(flag.clone())))
        .await
        .unwrap();
    let a = e.owner();
    assert!(matches!(
        e.remember(&a, decision()).await,
        Err(Error::Unavailable)
    ));
    assert_eq!(flag.load(Ordering::SeqCst), 0);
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

#[tokio::test]
async fn a_real_commit_with_a_lost_reply_replays_once_after_reopening() {
    let d = tempfile::tempdir().unwrap();
    let flag = Arc::new(AtomicU8::new(0));
    let e = Engine::open(Config::new(d.path().join("private")).with_sql(Intercept(flag.clone())))
        .await
        .unwrap();
    let a = e.owner();
    flag.store(2, Ordering::SeqCst);
    assert!(matches!(
        e.remember(&a, decision()).await,
        Err(Error::OutcomeUnknown)
    ));
    drop(e);
    let e = open(&d).await;
    let a = e.owner();
    let recovered = e.remember(&a, decision()).await.unwrap();
    let jobs = e.jobs(&a, "hexmem").await.unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].reference, recovered.reference);
}
#[tokio::test]
async fn failed_vector_publication_cannot_leave_an_untracked_file_after_withdrawal() {
    let d = tempfile::tempdir().unwrap();
    let flag = Arc::new(AtomicU8::new(0));
    let e = Engine::open(Config::new(d.path().join("private")).with_sql(Intercept(flag.clone())))
        .await
        .unwrap();
    let a = e.owner();
    let saved = e.remember(&a, decision()).await.unwrap();
    let model = hexmem::WordVectors::load(b"storage 1 0").unwrap();
    flag.store(3, Ordering::SeqCst);
    assert!(e.index_pending(&a, "hexmem", &model, 1).await.is_err());
    drop(e);
    let e = open(&d).await;
    let a = e.owner();
    e.forget(&a, &saved.reference).await.unwrap();
    e.purge(&a, "hexmem", 10).await.unwrap();
    assert!(
        std::fs::read_dir(d.path().join("private/vectors"))
            .unwrap()
            .next()
            .is_none(),
        "unowned sidecar left on disk"
    );
}
