mod support;
use hexmem::{Error, Reason};
use support::{decision, open};
use tempfile::tempdir;

#[tokio::test]
async fn reason_is_the_original_passage_or_unknown() {
    let dir = tempdir().unwrap();
    let engine = open(&dir).await;
    let first = engine.remember(&engine.owner(), decision()).await.unwrap();
    drop(engine);
    let engine = open(&dir).await;
    let actor = engine.owner();
    let packet = engine.explain(&actor, &first.reference).await.unwrap();
    let Reason::Documented { quote, citation } = packet.reason else {
        panic!("missing reason")
    };
    assert_eq!(quote, "so we can swap or build our own");
    assert_eq!(
        engine.inspect(&actor, &citation).await.unwrap(),
        quote.as_bytes()
    );
    let mut forged = citation.clone();
    forged.bytes.start = 0;
    assert!(engine.inspect(&actor, &forged).await.is_err());
    let mut bad = citation;
    bad.digest = "wrong".into();
    assert!(matches!(
        engine.inspect(&actor, &bad).await,
        Err(Error::Integrity)
    ));
    let mut cmd = decision();
    cmd.key = "standalone".into();
    cmd.rationale = None;
    let bare = engine.remember(&actor, cmd).await.unwrap();
    assert_eq!(
        engine
            .explain(&actor, &bare.reference)
            .await
            .unwrap()
            .reason,
        Reason::Unknown
    );
}
