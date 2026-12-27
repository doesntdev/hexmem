mod support;
use hexmem::{AsOf, Error, Rights};
use support::{decision, open};
#[tokio::test]
async fn authorized_hits_reuse_the_current_record_without_another_database_open() {
    let d = tempfile::tempdir().unwrap();
    let e = open(&d).await;
    let owner = e.owner();
    let r = e.remember(&owner, decision()).await.unwrap().reference;
    let reader = e.principal("reader").unwrap();
    e.set_grant(&owner, "hexmem", &reader, Rights::READ)
        .await
        .unwrap();
    let first = e.recall(&reader, &r.address, AsOf::Current).await.unwrap();
    // Test path isolation without touching a live database: inspect the instrumented read counters.
    let before = e.read_stats();
    let second = e.recall(&reader, &r.address, AsOf::Current).await.unwrap();
    assert_eq!(first, second);
    let after = e.read_stats();
    assert_eq!(before.database_opens, after.database_opens);
    assert_eq!(after.shared_hits, before.shared_hits + 1);
    let unauthorized = e.principal("no-grant").unwrap();
    assert!(matches!(
        e.recall(&unauthorized, &r.address, AsOf::Current).await,
        Err(Error::NotFound)
    ));
    let other = tempfile::tempdir().unwrap();
    let other_engine = open(&other).await;
    assert!(
        e.recall(
            &other_engine.principal("reader").unwrap(),
            &r.address,
            AsOf::Current
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn task_slots_do_not_survive_revoke_edit_or_memory_pressure() {
    let d = tempfile::tempdir().unwrap();
    let e = open(&d).await;
    let owner = e.owner();
    let reader = e.principal("reader").unwrap();
    e.set_grant(&owner, "hexmem", &reader, Rights::READ)
        .await
        .unwrap();
    let x = e.remember(&owner, decision()).await.unwrap().reference;
    e.with_task(async {
        for _ in 0..2 {e.recall(&reader,&x.address,AsOf::Current).await.unwrap();}
        assert_eq!(e.read_stats().task_hits,1);
        let (revoked,concurrent)=tokio::join!(biased;e.set_grant(&owner,"hexmem",&reader,Rights::NONE),e.recall(&reader,&x.address,AsOf::Current));
        revoked.unwrap();assert!(matches!(concurrent,Err(Error::NotFound)));
        assert!(e.recall(&reader,&x.address,AsOf::Current).await.is_err());
        e.set_grant(&owner,"hexmem",&reader,Rights::READ).await.unwrap();
        e.recall(&reader,&x.address,AsOf::Current).await.unwrap();
        let mut edit=decision();edit.key="new".into();edit.statement="different".into();
        let new=e.revise(&owner,&x,edit).await.unwrap();
        assert_eq!(e.recall(&reader,&x.address,AsOf::Current).await.unwrap().statement,"different");
        e.trim_cache().await;let before=e.read_stats();
        assert_eq!(e.recall(&reader,&x.address,AsOf::Current).await.unwrap().reference,new.reference);
        assert!(e.read_stats().database_opens>before.database_opens);
        e.forget(&owner,&new.reference).await.unwrap();assert!(e.recall(&reader,&x.address,AsOf::Current).await.is_err());
    }).await;
}
