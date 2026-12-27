mod support;
use hexmem::{AsOf, Config, Engine, Error};
use support::{decision, open};
use tempfile::tempdir;

#[tokio::test]
async fn a_lost_reply_cannot_duplicate_a_memory_or_job() {
    let dir = tempdir().unwrap();
    let engine = open(&dir).await;
    let first = engine.remember(&engine.owner(), decision()).await.unwrap();
    drop(engine);
    let engine = open(&dir).await;
    let actor = engine.owner();
    assert_eq!(first, engine.remember(&actor, decision()).await.unwrap());
    let record = engine
        .recall(&actor, &first.reference.address, AsOf::Current)
        .await
        .unwrap();
    assert_eq!(record.reference, first.reference);
    assert_eq!(record.reference.revision, 1);
    assert_eq!(record.statement, "Use replaceable storage services");
    let mut changed = decision();
    changed.source.push('!');
    assert!(matches!(
        engine.remember(&actor, changed).await,
        Err(Error::Conflict)
    ));
    drop(engine);
    let db = raw(&dir).await;
    for table in ["heads", "revisions", "sources", "receipts", "outbox"] {
        let row = db
            .query(format!("SELECT count(*) FROM {table}"), ())
            .await
            .unwrap()
            .next()
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.get::<i64>(0).unwrap(), 1, "{table}");
    }
    let source = db
        .query("SELECT body FROM sources", ())
        .await
        .unwrap()
        .next()
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        source.get_value(0).unwrap(),
        turso::Value::Blob(decision().source.into_bytes())
    );
}

async fn raw(dir: &tempfile::TempDir) -> turso::Connection {
    let path = dir.path().join("private/hexmem.db");
    turso::Builder::new_local(path.to_str().unwrap())
        .build()
        .await
        .unwrap()
        .connect()
        .unwrap()
}

#[tokio::test]
async fn rejects_partial_utf8_before_writing() {
    let dir = tempdir().unwrap();
    let engine = open(&dir).await;
    let mut cmd = decision();
    let start = cmd.source.find('—').unwrap();
    cmd.rationale = Some(start..start + 1);
    assert!(matches!(
        engine.remember(&engine.owner(), cmd).await,
        Err(Error::Invalid(_))
    ));
    drop(engine);
    let db = raw(&dir).await;
    let row = db
        .query("SELECT count(*) FROM sources", ())
        .await
        .unwrap()
        .next()
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get::<i64>(0).unwrap(), 0);
}

#[tokio::test]
async fn directory_has_one_owner_and_checks_its_migration_ledger() {
    let dir = tempdir().unwrap();
    let engine = open(&dir).await;
    let config = Config::new(dir.path().join("private"));
    assert!(matches!(
        Engine::open(config.clone()).await,
        Err(Error::Busy)
    ));
    drop(engine);
    let db = raw(&dir).await;
    db.execute("UPDATE migrations SET digest='altered' WHERE version=1", ())
        .await
        .unwrap();
    drop(db);
    assert!(matches!(Engine::open(config).await, Err(Error::Migration)));
}

#[tokio::test]
async fn failure_of_last_insert_rolls_back_the_whole_command() {
    let dir = tempdir().unwrap();
    drop(open(&dir).await);
    let db = raw(&dir).await;
    db.execute("DROP TABLE outbox", ()).await.unwrap();
    drop(db);
    let engine = open(&dir).await;
    assert!(engine.remember(&engine.owner(), decision()).await.is_err());
    drop(engine);
    let db = raw(&dir).await;
    for table in ["heads", "revisions", "sources", "receipts", "evidence"] {
        let row = db
            .query(format!("SELECT count(*) FROM {table}"), ())
            .await
            .unwrap()
            .next()
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.get::<i64>(0).unwrap(), 0, "{table}");
    }
}
