mod support;
use support::{decision, open};
use tempfile::tempdir;

#[tokio::test]
async fn vector_coverage_is_distinct_from_lexical_readiness() {
    let dir = tempdir().unwrap();
    let e = open(&dir).await;
    let record = e.remember(&e.owner(), decision()).await.unwrap();
    assert_eq!(
        record.reference,
        e.search(&e.owner(), "hexmem", "storage")
            .await
            .unwrap()
            .hits[0]
    );
    let view =
        serde_json::to_value(e.search(&e.owner(), "hexmem", "storage").await.unwrap()).unwrap();
    assert_eq!(view["semantic"], "unavailable");
}

use hexmem::{Coverage, Embedding, Error, Result, Space};
use std::time::Duration;

struct Axis;
impl Embedding for Axis {
    fn space(&self) -> Space {
        Space::cosine("test", "axis", "v1", 2)
    }
    fn embed(&self, text: &str) -> Result<Vec<f32>> {
        Ok(match text {
            "north" | "up" => vec![1., 0.],
            "east" => vec![0., 1.],
            "south" => vec![-1., 0.],
            "bad" => vec![f32::NAN, 1.],
            "short" => vec![0.],
            _ => vec![0., 0.],
        })
    }
}
#[tokio::test]
async fn vecstore_orders_cosine_and_validates_shapes_on_both_paths() {
    let d = tempdir().unwrap();
    let e = open(&d).await;
    let a = e.owner();
    e.enable_vectors(&a, "hexmem", &Axis.space()).await.unwrap();
    let mut ids = vec![];
    for word in ["north", "east", "south", "bad", "short"] {
        let mut c = decision();
        c.statement = word.into();
        c.key = word.into();
        ids.push(e.remember(&a, c).await.unwrap().reference);
    }
    let report = e.index_pending(&a, "hexmem", &Axis, 16).await.unwrap();
    assert_eq!((report.indexed, report.failed), (3, 2));
    drop(e);
    let e = open(&d).await;
    let a = e.owner();
    let page = e
        .semantic_search(&a, "hexmem", &Axis, "up", 10)
        .await
        .unwrap();
    assert_eq!(page.coverage, Coverage::Partial);
    assert_eq!(page.hits.len(), 3);
    for (i, expected) in [1., 0., -1.].into_iter().enumerate() {
        assert_eq!(page.hits[i].reference, ids[i]);
        assert!((page.hits[i].score - expected).abs() < 0.0001);
    }
    for bad in ["bad", "short", "zero"] {
        assert!(
            e.semantic_search(&a, "hexmem", &Axis, bad, 2)
                .await
                .is_err()
        );
    }
    let mut other = decision();
    other.scope = "private".into();
    other.statement = "north".into();
    e.remember(&a, other).await.unwrap();
    assert!(
        e.semantic_search(&a, "private", &Axis, "up", 2)
            .await
            .is_err()
    );
}
#[tokio::test]
async fn delayed_embedding_never_replaces_a_newer_record() {
    let d = tempdir().unwrap();
    let e = open(&d).await;
    let a = e.owner();
    let generation = e.enable_vectors(&a, "hexmem", &Axis.space()).await.unwrap();
    let r = e.remember(&a, decision()).await.unwrap().reference;
    let delayed = e
        .claim(&a, "hexmem", Duration::from_secs(60))
        .await
        .unwrap()
        .unwrap();
    let mut edit = decision();
    edit.key = "changed".into();
    edit.statement = "east".into();
    let next = e.revise(&a, &r, edit).await.unwrap();
    assert!(matches!(
        e.publish_embedding(&a, &delayed, &generation, vec![1., 0.])
            .await,
        Err(Error::Conflict)
    ));
    e.index_pending(&a, "hexmem", &Axis, 8).await.unwrap();
    drop(e);
    let e = open(&d).await;
    let a = e.owner();
    let page = e
        .semantic_search(&a, "hexmem", &Axis, "up", 2)
        .await
        .unwrap();
    assert_eq!(page.hits.len(), 1);
    assert_eq!(page.hits[0].reference, next.reference);
    let root = d.path().join("private/vectors");
    let blob = std::fs::read_dir(root)
        .unwrap()
        .map(|f| f.unwrap().path())
        .find(|p| p.extension().is_some_and(|s| s == "f32"))
        .unwrap();
    std::fs::remove_file(blob).unwrap();
    drop(e);
    let e = open(&d).await;
    let a = e.owner();
    assert!(
        e.semantic_search(&a, "hexmem", &Axis, "up", 2)
            .await
            .is_err()
    );
    assert_eq!(
        e.search(&a, "hexmem", "east").await.unwrap().hits,
        std::slice::from_ref(&next.reference)
    );
    assert_eq!(
        e.search(&a, "hexmem", "east").await.unwrap().semantic,
        Coverage::Partial
    );
    assert_eq!(
        e.index_pending(&a, "hexmem", &Axis, 8)
            .await
            .unwrap()
            .indexed,
        1
    );
    let fixed = e
        .semantic_search(&a, "hexmem", &Axis, "east", 1)
        .await
        .unwrap();
    assert_eq!(fixed.coverage, Coverage::Ready);
    assert_eq!(fixed.hits[0].reference, next.reference);
}

#[tokio::test]
async fn deleted_head_is_not_a_candidate_or_a_recoverable_job() {
    let d = tempdir().unwrap();
    let e = open(&d).await;
    let a = e.owner();
    let g = e.enable_vectors(&a, "hexmem", &Axis.space()).await.unwrap();
    let first = e.remember(&a, decision()).await.unwrap();
    let mut changed = decision();
    changed.key = "edit".into();
    e.revise(&a, &first.reference, changed).await.unwrap();
    let claim = e
        .claim(&a, "hexmem", Duration::from_secs(60))
        .await
        .unwrap()
        .unwrap();
    drop(e);
    // Simulate the committed removal of the current head while a worker was out of process.
    let path = d.path().join("private/hexmem.db");
    let db = turso::Builder::new_local(path.to_str().unwrap())
        .build()
        .await
        .unwrap()
        .connect()
        .unwrap();
    assert_eq!(
        db.execute("DELETE FROM heads WHERE scope='hexmem'", ())
            .await
            .unwrap(),
        1
    );
    drop(db);
    let e = open(&d).await;
    let a = e.owner();
    assert!(
        e.publish_embedding(&a, &claim, &g, vec![1., 0.])
            .await
            .is_err()
    );
    assert!(
        e.claim(&a, "hexmem", Duration::from_secs(60))
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        e.semantic_search(&a, "hexmem", &Axis, "up", 1)
            .await
            .unwrap()
            .hits
            .is_empty()
    );
}
