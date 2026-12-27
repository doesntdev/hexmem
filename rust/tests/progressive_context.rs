mod support;
use hexmem::{Depth, Error, Relation, Rights};
use support::{decision, open};
#[tokio::test]
async fn expansions_are_scoped_to_actor_revision_and_policy() {
    let d = tempfile::tempdir().unwrap();
    let e = open(&d).await;
    let a = e.owner();
    let reader = e.principal("reader").unwrap();
    let x = e.remember(&a, decision()).await.unwrap().reference;
    e.set_grant(&a, "hexmem", &reader, Rights::READ)
        .await
        .unwrap();
    let initial = e.context(&reader, &x, Depth::Resolve).await.unwrap();
    assert!(initial.record.is_none());
    let cursor = initial.cursor;
    let direct = e.expand(&reader, &cursor, Depth::Recall).await.unwrap();
    assert!(direct.record.is_some());
    assert!(direct.reason.is_none());
    assert!(e.expand(&a, &cursor, Depth::Explain).await.is_err());
    assert!(
        e.expand(&reader, &cursor, Depth::Explain)
            .await
            .unwrap()
            .reason
            .is_some()
    );
    let detail = e
        .expand(&reader, &cursor, Depth::Investigate)
        .await
        .unwrap();
    assert_eq!(
        detail.passage.as_deref(),
        Some("so we can swap or build our own")
    );
    assert_eq!(detail.history, vec![x.clone()]);
    let mut c = decision();
    c.key = "dissent".into();
    let y = e.remember(&a, c).await.unwrap().reference;
    let current = e.context(&reader, &x, Depth::Resolve).await.unwrap().cursor;
    e.link(&a, &x, Relation::ContradictedBy, &y).await.unwrap();
    assert!(matches!(
        e.expand(&reader, &current, Depth::Support).await,
        Err(Error::RefreshRequired)
    ));
    let fresh = e.context(&reader, &x, Depth::Support).await.unwrap();
    assert!(fresh.graph.unwrap().disputed);
    e.set_grant(&a, "hexmem", &reader, Rights::NONE)
        .await
        .unwrap();
    e.set_grant(&a, "hexmem", &reader, Rights::READ)
        .await
        .unwrap();
    assert!(matches!(
        e.expand(&reader, &fresh.cursor, Depth::Inspect).await,
        Err(Error::RefreshRequired)
    ));
}
