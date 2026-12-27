mod support;
use hexmem::{Reason, Relation};
use support::{decision, open};
#[tokio::test]
async fn cycles_terminate_and_related_is_not_a_reason() {
    let d = tempfile::tempdir().unwrap();
    let e = open(&d).await;
    let a = e.owner();
    let mut c = decision();
    c.rationale = None;
    let x = e.remember(&a, c.clone()).await.unwrap().reference;
    c.key = "other".into();
    c.statement = "Another design".into();
    let y = e.remember(&a, c.clone()).await.unwrap().reference;
    e.link(&a, &x, Relation::Related, &y).await.unwrap();
    e.link(&a, &y, Relation::Related, &x).await.unwrap();
    assert_eq!(e.explain(&a, &x).await.unwrap().reason, Reason::Unknown);
    assert!(e.walk(&a, &x, 1).await.unwrap().partial);
    let walk = e.walk(&a, &x, 12).await.unwrap();
    assert!(!walk.partial);
    assert_eq!(walk.edges.len(), 2);
    assert!(!walk.disputed);
    e.link(&a, &x, Relation::ContradictedBy, &y).await.unwrap();
    assert!(e.walk(&a, &x, 12).await.unwrap().disputed);
    c.scope = "other".into();
    let private = e.remember(&a, c).await.unwrap().reference;
    assert!(e.link(&a, &x, Relation::Related, &private).await.is_err());
}
