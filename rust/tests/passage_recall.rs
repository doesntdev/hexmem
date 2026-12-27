mod support;
use hexmem::{Accept, Config, Engine, Error, Reason, Rights, SourceEvent};
use support::{decision, open};
use tempfile::tempdir;

#[tokio::test]
async fn a_clue_only_in_an_original_passage_can_be_inspected_but_is_not_a_motive() {
    let d = tempdir().unwrap();
    let e = open(&d).await;
    let a = e.owner();
    let mut c = decision();
    c.rationale = None;
    c.source =
        "Unrelated line — 🙃\r\nThe subledger was required for reconciliation.\r\nDifferent topic."
            .into();
    let x = e.remember(&a, c).await.unwrap().reference;
    let results = e
        .contextualize(&a, "hexmem", "subledger", None, None)
        .await
        .unwrap();
    let json = serde_json::to_value(&results).unwrap();
    assert_eq!(
        json["leads"][0]["text"],
        "The subledger was required for reconciliation."
    );
    assert!(results.matches.is_empty());
    assert_eq!(e.explain(&a, &x).await.unwrap().reason, Reason::Unknown);
    let citation = serde_json::from_value(json["leads"][0]["citation"].clone()).unwrap();
    let reader = e.principal("reader").unwrap();
    e.set_grant(&a, "hexmem", &reader, Rights::READ)
        .await
        .unwrap();
    assert_eq!(
        e.inspect(&reader, &citation).await.unwrap(),
        b"The subledger was required for reconciliation."
    );
    e.set_grant(&a, "hexmem", &reader, Rights::NONE)
        .await
        .unwrap();
    assert!(matches!(
        e.inspect(&reader, &citation).await,
        Err(Error::NotFound)
    ));
    let dest = d.path().join("restored");
    e.restore_scope(
        &a,
        "hexmem",
        &e.export_scope(&a, "hexmem").await.unwrap(),
        &dest,
    )
    .await
    .unwrap();
    let restored = Engine::open(Config::new(dest)).await.unwrap();
    let packet = restored
        .contextualize(&restored.owner(), "hexmem", "subledger", None, None)
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(&packet).unwrap()["leads"],
        json["leads"]
    );
    e.forget(&a, &x).await.unwrap();
    assert!(e.inspect(&a, &citation).await.is_err());
    assert_eq!(
        serde_json::to_value(
            e.contextualize(&a, "hexmem", "subledger", None, None)
                .await
                .unwrap()
        )
        .unwrap()["leads"],
        serde_json::json!([])
    );
}
#[tokio::test]
async fn raw_event_siblings_are_not_searchable_when_one_proposal_is_accepted() {
    let d = tempdir().unwrap();
    let e = open(&d).await;
    let a = e.owner();
    let s = SourceEvent {
        key: "evt".into(),
        origin: "minutes".into(),
        text: "Decision: storage\nReason: cheaper\nDecision: unpublished-subledger".into(),
    };
    let event = e
        .learn_local(&a, "hexmem", e.capture(&a, "hexmem", &s).await.unwrap())
        .await
        .unwrap();
    e.accept(
        &a,
        "hexmem",
        Accept {
            event: event.id,
            index: 0,
            correction: None,
        },
    )
    .await
    .unwrap();
    let out = e
        .contextualize(&a, "hexmem", "subledger", None, None)
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(out).unwrap()["leads"],
        serde_json::json!([])
    );
}
