mod support;
use hexmem::{Depth, Error, Relation};
use support::{decision, open};
#[tokio::test]
async fn fresh_dissent_invalidates_the_previously_empty_reason_graph() {
    let d = tempfile::tempdir().unwrap();
    let e = open(&d).await;
    let a = e.owner();
    let first = e.remember(&a, decision()).await.unwrap().reference;
    let mut c = decision();
    c.key = "dissent".into();
    let second = e.remember(&a, c).await.unwrap().reference;
    let context = e.context(&a, &first, Depth::Support).await.unwrap();
    assert!(!context.graph.unwrap().disputed);
    let before = e.read_stats();
    let same = e.context(&a, &first, Depth::Support).await.unwrap();
    assert!(!same.graph.unwrap().disputed);
    assert_eq!(e.read_stats().reason_hits, before.reason_hits + 1);
    e.link(&a, &first, Relation::ContradictedBy, &second)
        .await
        .unwrap();
    assert!(matches!(
        e.expand(&a, &context.cursor, Depth::Support).await,
        Err(Error::RefreshRequired)
    ));
    let updated = e.context(&a, &first, Depth::Support).await.unwrap();
    assert!(updated.graph.unwrap().disputed);
    let cold = e.read_stats();
    e.trim_cache().await;
    e.context(&a, &first, Depth::Support).await.unwrap();
    assert_eq!(cold.reason_hits, e.read_stats().reason_hits);
}

#[tokio::test]
async fn coalesced_prefetch_is_cancelled_on_a_project_switch() {
    let d = tempfile::tempdir().unwrap();
    let e = open(&d).await;
    let a = e.owner();
    let x = e.remember(&a, decision()).await.unwrap().reference;
    let mut c = decision();
    c.scope = "other".into();
    let y = e.remember(&a, c).await.unwrap().reference;
    let first = e.select_project(&a, "hexmem").await.unwrap();
    let warmed = e
        .prefetch(&a, &first, &[x.clone(), x.clone()])
        .await
        .unwrap();
    assert_eq!(warmed, 1);
    let before = e.read_stats();
    e.context(&a, &x, Depth::Support).await.unwrap();
    assert_eq!(e.read_stats().reason_hits, before.reason_hits + 1);
    assert_eq!(
        e.prefetch(&a, &first, std::slice::from_ref(&x))
            .await
            .unwrap(),
        0
    );
    let next = e.select_project(&a, "other").await.unwrap();
    assert!(
        e.prefetch(&a, &first, std::slice::from_ref(&x))
            .await
            .is_err()
    );
    assert!(e.prefetch(&a, &next, &[x]).await.is_err());
    assert_eq!(e.prefetch(&a, &next, &[y]).await.unwrap(), 1);
    e.trim_cache().await;
    assert!(e.prefetch(&a, &next, &[]).await.is_err());
}
