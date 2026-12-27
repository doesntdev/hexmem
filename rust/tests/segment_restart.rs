mod support;
use hexmem::{Config, Embedding, Engine, Error, Reason, WordVectors};
use support::{decision, open};
use tempfile::tempdir;
fn large() -> hexmem::Command {
    let mut c = decision();
    let mut s = "A source — with multiple words.\n".repeat(4096);
    let pos = s.len();
    s.push_str("exact original — rationale");
    c.rationale = Some(pos..s.len());
    c.source = s;
    c
}
#[tokio::test]
async fn cold_sources_are_compressed_checked_and_restored_without_changing_offsets() {
    let d = tempdir().unwrap();
    let e = open(&d).await;
    let a = e.owner();
    let x = e.remember(&a, large()).await.unwrap().reference;
    let exported = e.export_scope(&a, "hexmem").await.unwrap();
    let dest = d.path().join("restored");
    e.restore_scope(&a, "hexmem", &exported, &dest)
        .await
        .unwrap();
    drop(e);
    let restored = Engine::open(Config::new(dest)).await.unwrap();
    let Reason::Documented { citation, .. } = restored
        .explain(&restored.owner(), &x)
        .await
        .unwrap()
        .reason
    else {
        panic!()
    };
    assert_eq!(
        restored
            .inspect(&restored.owner(), &citation)
            .await
            .unwrap(),
        "exact original — rationale".as_bytes()
    );
    let db = raw(&d).await;
    let row = db
        .query("SELECT length(body) FROM sources", ())
        .await
        .unwrap()
        .next()
        .await
        .unwrap()
        .unwrap();
    assert!(
        row.get::<i64>(0).unwrap() < 4096,
        "cold payload still inline"
    );
    assert_eq!(
        db.execute("DELETE FROM archive_blocks", ()).await.unwrap(),
        1
    );
    drop(db);
    let e = open(&d).await;
    assert!(matches!(
        e.inspect(&e.owner(), &citation).await,
        Err(Error::Integrity)
    ));
    assert!(e.export_scope(&e.owner(), "hexmem").await.is_err());
}
async fn raw(d: &tempfile::TempDir) -> turso::Connection {
    turso::Builder::new_local(d.path().join("private/hexmem.db").to_str().unwrap())
        .build()
        .await
        .unwrap()
        .connect()
        .unwrap()
}

#[tokio::test]
async fn immutable_generations_and_recent_deltas_are_lazy_and_scope_local() {
    let d = tempdir().unwrap();
    let e = open(&d).await;
    let a = e.owner();
    let model = WordVectors::load(b"storage 1 0\nreview 0 1").unwrap();
    for tag in ["hexmem", "unrelated"] {
        let mut cmd = decision();
        cmd.scope = tag.into();
        e.remember(&a, cmd).await.unwrap();
        e.index_pending(&a, tag, &model, 8).await.unwrap();
    }
    let old = e
        .semantic_search(&a, "hexmem", &model, "storage", 4)
        .await
        .unwrap()
        .generation;
    let stage = e
        .stage_index(&a, "hexmem", &model, 8)
        .await
        .unwrap()
        .generation;
    drop(e);
    let e = open(&d).await;
    let a = e.owner();
    assert_eq!(e.read_stats().segments_loaded, 0);
    assert_eq!(
        e.semantic_search(&a, "hexmem", &model, "storage", 4)
            .await
            .unwrap()
            .generation,
        old
    );
    assert_eq!(e.read_stats().segments_loaded, 1);
    e.semantic_search(&a, "hexmem", &model, "storage", 4)
        .await
        .unwrap();
    assert_eq!(e.read_stats().segments_loaded, 1);
    assert_eq!(
        e.activate_index(&a, "hexmem", &model.space())
            .await
            .unwrap(),
        stage
    );
    drop(e);
    let e = open(&d).await;
    let a = e.owner();
    assert_eq!(e.read_stats().segments_loaded, 0);
    let mut cmd = decision();
    cmd.key = "delta".into();
    cmd.statement = "review".into();
    let recent = e.remember(&a, cmd).await.unwrap();
    e.index_pending(&a, "hexmem", &model, 8).await.unwrap();
    let page = e
        .semantic_search(&a, "hexmem", &model, "review", 4)
        .await
        .unwrap();
    assert_eq!(page.generation, stage);
    assert_eq!(page.hits[0].reference, recent.reference);
    assert_eq!(page.hits.len(), 2);
    assert_eq!(e.read_stats().segments_loaded, 2);
    e.forget(&a, &recent.reference).await.unwrap();
    assert_eq!(
        e.semantic_search(&a, "hexmem", &model, "review", 4)
            .await
            .unwrap()
            .hits
            .len(),
        1
    );
}
#[tokio::test]
async fn accepted_large_source_withdrawal_cleans_both_archive_blocks() {
    let d = tempdir().unwrap();
    let e = open(&d).await;
    let a = e.owner();
    let source = hexmem::SourceEvent {
        key: "large".into(),
        origin: "memo".into(),
        text: format!("Decision: example\nReason: because\n{}", "abc".repeat(9000)),
    };
    let event = e.capture(&a, "hexmem", &source).await.unwrap();
    let learned = e.learn_local(&a, "hexmem", event).await.unwrap();
    let r = e
        .accept(
            &a,
            "hexmem",
            hexmem::Accept {
                event: learned.id,
                index: 0,
                correction: None,
            },
        )
        .await
        .unwrap();
    e.forget(&a, &r.reference).await.unwrap();
    drop(e);
    let db = raw(&d).await;
    let row = db
        .query("SELECT count(*) FROM archive_blocks", ())
        .await
        .unwrap()
        .next()
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get::<i64>(0).unwrap(), 0);
}

/// Exit without dropping the engine or closing the database to test WAL recovery
/// on both sides of the activation boundary. Never point this at a real root.
#[tokio::test]
async fn process_exit_before_and_after_activation_preserves_one_complete_generation() {
    let model = WordVectors::load(b"storage 1 0\nreview 0 1").unwrap();
    let replacement = WordVectors::load(b"storage 0 1\nreview 1 0").unwrap();
    if let Ok(phase) = std::env::var("HEXMEM_CHILD_PHASE") {
        let path = std::env::current_dir().unwrap().join("interrupted");
        assert!(
            path.parent()
                .unwrap()
                .join("owned-hexmem-fixture")
                .is_file()
        );
        let e = Engine::open(Config::new(path)).await.unwrap();
        let a = e.owner();
        if phase == "before" {
            e.stage_index(&a, "hexmem", &replacement, 4).await.unwrap();
        } else {
            e.activate_index(&a, "hexmem", &replacement.space())
                .await
                .unwrap();
        }
        std::process::exit(37);
    }
    let d = tempdir().unwrap();
    std::fs::write(d.path().join("owned-hexmem-fixture"), []).unwrap();
    let config = Config::new(d.path().join("interrupted"));
    let e = Engine::open(config.clone()).await.unwrap();
    let a = e.owner();
    let r = e.remember(&a, decision()).await.unwrap();
    e.index_pending(&a, "hexmem", &model, 8).await.unwrap();
    drop(e);
    for (phase, adapter) in [("before", &model), ("after", &replacement)] {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .current_dir(d.path())
            .env("HEXMEM_CHILD_PHASE", phase)
            .args([
                "--exact",
                "process_exit_before_and_after_activation_preserves_one_complete_generation",
            ])
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(37));
        let e = Engine::open(config.clone()).await.unwrap();
        let selected = e
            .semantic_search(&e.owner(), "hexmem", adapter, "storage", 2)
            .await
            .unwrap();
        assert_eq!(selected.hits[0].reference, r.reference);
    }
}
