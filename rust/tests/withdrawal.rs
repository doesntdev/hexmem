mod support;
use hexmem::{Depth, Relation};
use support::{decision, open};
use tempfile::tempdir;
#[tokio::test]
async fn superseded_counterevidence_is_not_a_current_dispute() {
    let d = tempdir().unwrap();
    let e = open(&d).await;
    let a = e.owner();
    let x = e.remember(&a, decision()).await.unwrap().reference;
    let mut c = decision();
    c.key = "dissent".into();
    let y = e.remember(&a, c.clone()).await.unwrap().reference;
    e.link(&a, &x, Relation::ContradictedBy, &y).await.unwrap();
    assert!(
        e.context(&a, &x, Depth::Support)
            .await
            .unwrap()
            .graph
            .unwrap()
            .disputed
    );
    c.key = "retract".into();
    e.revise(&a, &y, c).await.unwrap();
    assert!(
        !e.context(&a, &x, Depth::Support)
            .await
            .unwrap()
            .graph
            .unwrap()
            .disputed
    );
}

use hexmem::{Accept, AsOf, Error, Reason, Retention, SourceEvent, WordVectors};
#[tokio::test]
async fn forget_denies_all_paths_before_cleanup_and_fences_late_indexing() {
    let d = tempdir().unwrap();
    let e = open(&d).await;
    let a = e.owner();
    let x = e.remember(&a, decision()).await.unwrap().reference;
    let model = WordVectors::load(b"storage 1 0").unwrap();
    e.index_pending(&a, "hexmem", &model, 4).await.unwrap();
    let g = e
        .semantic_search(&a, "hexmem", &model, "storage", 1)
        .await
        .unwrap()
        .generation;
    let Reason::Documented { citation, .. } = e.explain(&a, &x).await.unwrap().reason else {
        panic!()
    };
    let cursor = e.context(&a, &x, Depth::Explain).await.unwrap().cursor;
    let mut c = decision();
    c.key = "later".into();
    let y = e.revise(&a, &x, c).await.unwrap().reference;
    assert!(e.forget(&a, &x).await.is_err());
    let claimed = e
        .claim(&a, "hexmem", std::time::Duration::from_secs(60))
        .await
        .unwrap()
        .unwrap();
    let receipt = e.forget(&a, &y).await.unwrap();
    assert_eq!(receipt.pending_files, 1);
    assert!(e.inspect(&a, &citation).await.is_err());
    assert!(e.explain(&a, &x).await.is_err());
    assert!(e.expand(&a, &cursor, Depth::Recall).await.is_err());
    assert!(matches!(
        e.recall(
            &a,
            &x.address,
            AsOf::At {
                effective: 100,
                known: i64::MAX
            }
        )
        .await,
        Err(Error::NotFound)
    ));
    assert!(e.remember(&a, decision()).await.is_err());
    assert!(
        e.publish_embedding(&a, &claimed, &g, vec![1., 0.])
            .await
            .is_err()
    );
    drop(e);
    let e = open(&d).await;
    let a = e.owner();
    assert!(
        e.search(&a, "hexmem", "storage")
            .await
            .unwrap()
            .hits
            .is_empty()
    );
    assert!(
        e.semantic_search(&a, "hexmem", &model, "storage", 10)
            .await
            .unwrap()
            .hits
            .is_empty()
    );
    assert_eq!(e.purge(&a, "hexmem", 16).await.unwrap(), 1);
    assert_eq!(e.purge(&a, "hexmem", 16).await.unwrap(), 0);
    assert!(e.explain(&a, &y).await.is_err());
    assert!(
        std::fs::read_dir(d.path().join("private/vectors"))
            .unwrap()
            .next()
            .is_none()
    );
}
#[tokio::test]
async fn reversible_cooling_and_expiry_do_not_rewrite_history() {
    let d = tempdir().unwrap();
    let e = open(&d).await;
    let a = e.owner();
    let one = e.remember(&a, decision()).await.unwrap().reference;
    let mut c = decision();
    c.key = "other".into();
    let two = e.remember(&a, c).await.unwrap().reference;
    let (first, second) = if one.address.id < two.address.id {
        (one, two)
    } else {
        (two, one)
    };
    let policy = Retention {
        cool_at: Some(1),
        expire_at: None,
    };
    e.set_retention(&a, &first, policy).await.unwrap();
    assert_eq!(
        e.search(&a, "hexmem", "storage").await.unwrap().hits[0],
        second
    );
    e.set_retention(&a, &first, Retention::default())
        .await
        .unwrap();
    assert_eq!(
        e.search(&a, "hexmem", "storage").await.unwrap().hits[0],
        first
    );
    e.set_retention(
        &a,
        &first,
        Retention {
            cool_at: None,
            expire_at: Some(1),
        },
    )
    .await
    .unwrap();
    assert_eq!(
        e.search(&a, "hexmem", "storage").await.unwrap().hits,
        [second]
    );
    assert!(e.recall(&a, &first.address, AsOf::Current).await.is_err());
    assert!(e.explain(&a, &first).await.is_ok());
}
#[tokio::test]
async fn withdrawing_one_accepted_item_disables_the_shared_source_not_the_sibling_citation() {
    let d = tempdir().unwrap();
    let e = open(&d).await;
    let a = e.owner();
    let source = SourceEvent {
        key: "discussion".into(),
        origin: "meeting".into(),
        text: "Decision: alpha\nReason: red\nDecision: beta\nReason: blue".into(),
    };
    let event = e.capture(&a, "hexmem", &source).await.unwrap();
    let id = e.learn_local(&a, "hexmem", event).await.unwrap().id;
    let accept = |index| Accept {
        event: id.clone(),
        index,
        correction: None,
    };
    let x = e.accept(&a, "hexmem", accept(0)).await.unwrap();
    let y = e.accept(&a, "hexmem", accept(1)).await.unwrap();
    let receipt = e.forget(&a, &x.reference).await.unwrap();
    assert_eq!(receipt.retained_references, 1);
    assert!(e.review(&a, "hexmem", &id).await.is_err());
    assert!(e.capture(&a, "hexmem", &source).await.is_err());
    assert!(
        matches!(e.explain(&a,&y.reference).await.unwrap().reason,Reason::Documented{quote,..} if quote=="blue")
    );
}

#[tokio::test]
async fn writer_cannot_withdraw_another_authors_revision_or_its_history() {
    let d = tempdir().unwrap();
    let e = open(&d).await;
    let a = e.owner();
    let writer = e.principal("writer").unwrap();
    e.set_grant(&a, "hexmem", &writer, hexmem::Rights::WRITE)
        .await
        .unwrap();
    let x = e.remember(&a, decision()).await.unwrap().reference;
    let mut cmd = decision();
    cmd.key = "changed".into();
    let r = e.revise(&writer, &x, cmd).await.unwrap().reference;
    assert!(matches!(e.forget(&writer, &r).await, Err(Error::NotFound)));
    assert!(e.explain(&a, &x).await.is_ok());
    let first = e.forget(&a, &r).await.unwrap();
    let replay = e.forget(&a, &r).await.unwrap();
    assert_eq!(first.reference, replay.reference);
}
