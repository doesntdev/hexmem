mod support;
use hexmem::{AsOf, Error, Reason, Rights};
use support::{decision, open};
use tempfile::tempdir;

#[tokio::test]
async fn every_citation_obeys_current_permissions() {
    let dir = tempdir().unwrap();
    let e = open(&dir).await;
    let owner = e.owner();
    let reader = e.principal("reader").unwrap();
    assert!(e.principal("owner").is_err());
    let r = e.remember(&owner, decision()).await.unwrap().reference;
    assert!(matches!(e.explain(&reader, &r).await, Err(Error::NotFound)));
    e.set_grant(&owner, "hexmem", &reader, Rights::READ)
        .await
        .unwrap();
    let Reason::Documented { citation, .. } = e.explain(&reader, &r).await.unwrap().reason else {
        panic!()
    };
    assert!(e.inspect(&reader, &citation).await.is_ok());
    assert!(
        e.set_grant(&reader, "hexmem", &reader, Rights::ADMIN)
            .await
            .is_err()
    );
    assert!(e.remember(&reader, decision()).await.is_err());
    e.set_grant(&owner, "hexmem", &reader, Rights::NONE)
        .await
        .unwrap();
    assert!(matches!(
        e.inspect(&reader, &citation).await,
        Err(Error::NotFound)
    ));
    assert!(matches!(
        e.recall(
            &reader,
            &r.address,
            AsOf::At {
                effective: 100,
                known: i64::MAX
            }
        )
        .await,
        Err(Error::NotFound)
    ));
    let other = tempdir().unwrap();
    let outsider = open(&other).await;
    assert!(matches!(
        e.explain(&outsider.owner(), &r).await,
        Err(Error::NotFound)
    ));
}

#[tokio::test]
async fn share_allows_delegating_reads_but_not_admin() {
    let dir = tempdir().unwrap();
    let e = open(&dir).await;
    let share = e.principal("share").unwrap();
    let target = e.principal("target").unwrap();
    e.set_grant(&e.owner(), "hexmem", &share, Rights::SHARE)
        .await
        .unwrap();
    e.set_grant(&share, "hexmem", &target, Rights::READ)
        .await
        .unwrap();
    assert!(
        e.set_grant(&share, "hexmem", &target, Rights::ADMIN)
            .await
            .is_err()
    );
    e.set_grant(&e.owner(), "hexmem", &target, Rights::ADMIN)
        .await
        .unwrap();
    assert!(
        e.set_grant(&share, "hexmem", &target, Rights::NONE)
            .await
            .is_err()
    );
}
