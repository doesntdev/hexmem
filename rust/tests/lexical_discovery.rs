mod support;
use hexmem::{Error, Rights};
use support::{decision, open};
#[tokio::test]
async fn find_a_decision_without_an_id_and_do_not_leak_foreign_aliases() {
    let dir = tempfile::tempdir().unwrap();
    let e = open(&dir).await;
    let a = e.owner();
    let mut first = decision();
    first.aliases = vec!["Storage Policy".into()];
    let x = e.remember(&a, first.clone()).await.unwrap().reference;
    first.scope = "private".into();
    e.remember(&a, first).await.unwrap();
    let viewer = e.principal("reader").unwrap();
    e.set_grant(&a, "hexmem", &viewer, Rights::READ)
        .await
        .unwrap();
    assert_eq!(
        e.search(&viewer, "hexmem", "Why replaceable STORAGE?")
            .await
            .unwrap()
            .hits[0],
        x
    );
    assert!(matches!(
        e.search(&viewer, "private", "storage").await,
        Err(Error::NotFound)
    ));
    let scopes = ["private", "hexmem"];
    assert_eq!(
        e.resolve_alias(&viewer, &scopes, "storage policy")
            .await
            .unwrap(),
        x
    );
    assert!(matches!(
        e.resolve_alias(&a, &scopes, "storage policy").await,
        Err(Error::Ambiguous)
    ));
    let mut edit = decision();
    edit.key = "new".into();
    edit.statement = "New rule".into();
    edit.rationale = None;
    e.revise(&a, &x, edit).await.unwrap();
    assert!(
        e.search(&viewer, "hexmem", "storage")
            .await
            .unwrap()
            .hits
            .is_empty()
    );
    assert!(matches!(
        e.resolve_alias(&viewer, &scopes, "storage policy").await,
        Err(Error::NotFound)
    ));
}
