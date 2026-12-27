mod support;
use hexmem::{AsOf, Error, Reason};
use support::{decision, open};
use tempfile::tempdir;

#[tokio::test]
async fn correction_preserves_the_original_reason_and_receipt() {
    let dir = tempdir().unwrap();
    let e = open(&dir).await;
    let a = e.owner();
    let first = e.remember(&a, decision()).await.unwrap().reference;
    let before = e.recall(&a, &first.address, AsOf::Current).await.unwrap();
    let mut correction = decision();
    correction.source = "maintenance".into();
    correction.rationale = Some(0..11);
    correction.key = "edit".into();
    let next = e.revise(&a, &first, correction.clone()).await.unwrap();
    assert_eq!(next, e.revise(&a, &first, correction).await.unwrap());
    assert_eq!(next.reference.revision, 2);
    let now = e.recall(&a, &first.address, AsOf::Current).await.unwrap();
    assert_eq!(now.reference, next.reference);
    assert_eq!(
        e.recall(
            &a,
            &first.address,
            AsOf::At {
                effective: 100,
                known: before.recorded_at
            }
        )
        .await
        .unwrap(),
        before
    );
    assert!(matches!(
        e.recall(
            &a,
            &first.address,
            AsOf::At {
                effective: 99,
                known: i64::MAX
            }
        )
        .await,
        Err(Error::NotFound)
    ));
    assert!(
        matches!(e.explain(&a,&now.reference).await.unwrap().reason,Reason::Documented{quote,..} if quote=="maintenance")
    );
    assert!(
        matches!(e.explain(&a,&first).await.unwrap().reason,Reason::Documented{quote,..} if quote=="so we can swap or build our own")
    );
}

#[tokio::test]
async fn competing_updates_cannot_both_win() {
    let dir = tempdir().unwrap();
    let e = open(&dir).await;
    let a = e.owner();
    let r = e.remember(&a, decision()).await.unwrap().reference;
    let mut left = decision();
    left.key = "left".into();
    let mut right = decision();
    right.key = "right".into();
    let (x, y) = tokio::join!(e.revise(&a, &r, left), e.revise(&a, &r, right));
    assert!(matches!(
        (x, y),
        (Ok(_), Err(Error::Conflict)) | (Err(Error::Conflict), Ok(_))
    ));
    assert_eq!(
        e.recall(&a, &r.address, AsOf::Current)
            .await
            .unwrap()
            .reference
            .revision,
        2
    );
}
