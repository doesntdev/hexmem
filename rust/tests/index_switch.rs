mod support;
use std::process::Command;
use support::{decision, open};
use tempfile::tempdir;

#[tokio::test]
async fn operator_stages_then_activates_an_offline_model() {
    let d = tempdir().unwrap();
    let e = open(&d).await;
    e.remember(&e.owner(), decision()).await.unwrap();
    drop(e);
    let model = d.path().join("model.txt");
    std::fs::write(&model, "storage 1 0\n").unwrap();
    for operation in ["stage", "activate"] {
        let out = Command::new(env!("CARGO_BIN_EXE_hexmem"))
            .arg("--root")
            .arg(d.path().join("private"))
            .args(["--scope", "hexmem", "--embeddings"])
            .arg(&model)
            .arg(operation)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{operation}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let json = serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap();
        assert_eq!(json["active"], operation == "activate");
    }
}

use hexmem::{Embedding, Error, WordVectors};
#[tokio::test]
async fn edits_during_reindex_are_replayed_before_swapping_equal_width_models() {
    let d = tempdir().unwrap();
    let e = open(&d).await;
    let a = e.owner();
    let m1 = WordVectors::load(b"storage 1 0\npolicy 0 1\n").unwrap();
    let m2 = WordVectors::load(b"storage 0 1\npolicy 1 0\n").unwrap();
    let r = e.remember(&a, decision()).await.unwrap().reference;
    e.index_pending(&a, "hexmem", &m1, 10).await.unwrap();
    let g = e
        .stage_index(&a, "hexmem", &m2, 1)
        .await
        .unwrap()
        .generation;
    let mut cmd = decision();
    cmd.key = "edit".into();
    cmd.statement = "policy".into();
    let r = e.revise(&a, &r, cmd).await.unwrap();
    assert!(matches!(
        e.activate_index(&a, "hexmem", &m2.space()).await,
        Err(Error::Conflict)
    ));
    e.index_pending(&a, "hexmem", &m1, 10).await.unwrap();
    assert_eq!(
        e.semantic_search(&a, "hexmem", &m1, "policy", 1)
            .await
            .unwrap()
            .hits[0]
            .reference,
        r.reference
    );
    drop(e);
    let e = open(&d).await;
    let a = e.owner();
    let resumed = e.stage_index(&a, "hexmem", &m2, 1).await.unwrap();
    assert_eq!(resumed.generation, g);
    assert_eq!(resumed.written, 1);
    assert_eq!(
        e.activate_index(&a, "hexmem", &m2.space()).await.unwrap(),
        g
    );
    assert!(matches!(
        e.semantic_search(&a, "hexmem", &m1, "policy", 1).await,
        Err(Error::Unavailable)
    ));
    assert_eq!(
        e.semantic_search(&a, "hexmem", &m2, "policy", 1)
            .await
            .unwrap()
            .hits[0]
            .reference,
        r.reference
    );
}
#[tokio::test]
async fn missing_staging_file_refuses_promotion_and_can_be_rebuilt() {
    let d = tempdir().unwrap();
    let e = open(&d).await;
    let a = e.owner();
    let m = WordVectors::load(b"storage 1 0").unwrap();
    e.remember(&a, decision()).await.unwrap();
    e.stage_index(&a, "hexmem", &m, 1).await.unwrap();
    let file = std::fs::read_dir(d.path().join("private/vectors"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    std::fs::remove_file(file).unwrap();
    assert!(e.activate_index(&a, "hexmem", &m.space()).await.is_err());
    assert_eq!(e.stage_index(&a, "hexmem", &m, 1).await.unwrap().written, 1);
    e.activate_index(&a, "hexmem", &m.space()).await.unwrap();
    assert_eq!(
        e.semantic_search(&a, "hexmem", &m, "storage", 1)
            .await
            .unwrap()
            .hits
            .len(),
        1
    );
}

#[tokio::test]
async fn restoring_a_cooled_out_record_after_model_change_requeues_its_vector() {
    use hexmem::{Coverage, Retention};
    let d = tempdir().unwrap();
    let e = open(&d).await;
    let a = e.owner();
    let x = e.remember(&a, decision()).await.unwrap().reference;
    let old = WordVectors::load(b"storage 1 0").unwrap();
    let new = WordVectors::load(b"storage 0 1").unwrap();
    e.index_pending(&a, "hexmem", &old, 1).await.unwrap();
    e.set_retention(
        &a,
        &x,
        Retention {
            cool_at: None,
            expire_at: Some(1),
        },
    )
    .await
    .unwrap();
    e.stage_index(&a, "hexmem", &new, 4).await.unwrap();
    e.activate_index(&a, "hexmem", &new.space()).await.unwrap();
    e.set_retention(&a, &x, Retention::default()).await.unwrap();
    assert_eq!(
        e.search(&a, "hexmem", "storage").await.unwrap().semantic,
        Coverage::Partial
    );
    assert_eq!(
        e.index_pending(&a, "hexmem", &new, 4)
            .await
            .unwrap()
            .indexed,
        1
    );
    assert_eq!(
        e.semantic_search(&a, "hexmem", &new, "storage", 1)
            .await
            .unwrap()
            .hits[0]
            .reference,
        x
    );
}
