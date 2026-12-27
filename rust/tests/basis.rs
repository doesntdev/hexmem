mod support;
use hexmem::{Accept, AsOf, Relation, SourceEvent};
use serde_json::json;
use support::{decision, open};
#[tokio::test]
async fn an_assertion_is_not_a_verification_just_because_an_edge_says_so() {
    let d = tempfile::tempdir().unwrap();
    let e = open(&d).await;
    let a = e.owner();
    let r = e.remember(&a, decision()).await.unwrap().reference;
    let mut cmd = decision();
    cmd.key = "another".into();
    let other = e.remember(&a, cmd).await.unwrap().reference;
    assert!(e.link(&a, &r, Relation::VerifiedBy, &other).await.is_err());
    e.link(&a, &r, Relation::SupportedBy, &other).await.unwrap();
    assert_eq!(
        json!(e.recall(&a, &r.address, AsOf::Current).await.unwrap())["basis"],
        "asserted"
    );
}
#[tokio::test]
async fn accepting_a_proposal_does_not_erase_how_the_claim_was_derived() {
    let d = tempfile::tempdir().unwrap();
    let e = open(&d).await;
    let a = e.owner();
    let event = e
        .capture(
            &a,
            "hexmem",
            &SourceEvent {
                key: "memo".into(),
                origin: "session".into(),
                text: "Decision: use storage".into(),
            },
        )
        .await
        .unwrap();
    let ready = e.learn_local(&a, "hexmem", event).await.unwrap();
    let r = e
        .accept(
            &a,
            "hexmem",
            Accept {
                event: ready.id,
                index: 0,
                correction: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(
        json!(e.explain(&a, &r.reference).await.unwrap())["record"]["basis"],
        "inferred"
    );
}

#[tokio::test]
async fn an_observation_is_pinned_to_exact_text_and_verification_is_distinct_from_support() {
    use hexmem::{Basis, Rights};
    let d = tempfile::tempdir().unwrap();
    let e = open(&d).await;
    let owner = e.owner();
    let writer = e.principal("writer").unwrap();
    e.set_grant(&owner, "hexmem", &writer, Rights::WRITE)
        .await
        .unwrap();
    let decision = e.remember(&writer, decision()).await.unwrap().reference;
    let mut log = support::decision();
    log.key = "proof".into();
    log.rationale = None;
    log.source = "Verification completed".into();
    assert!(e.observe(&owner, log.clone()).await.is_err());
    log.statement = log.source.clone();
    assert!(e.observe(&writer, log.clone()).await.is_err());
    let observation = e.observe(&owner, log.clone()).await.unwrap().reference;
    assert!(e.remember(&owner, log).await.is_err());
    assert!(
        e.link(&writer, &decision, Relation::VerifiedBy, &observation)
            .await
            .is_err()
    );
    e.link(&owner, &decision, Relation::VerifiedBy, &observation)
        .await
        .unwrap();
    let packet = e
        .contextualize(&writer, "hexmem", "storage", None, None)
        .await
        .unwrap();
    assert_eq!(
        packet.matches[0].verifications[0].record.basis,
        Basis::Observed
    );
    assert!(packet.matches[0].supporting.is_empty());
    assert!(!packet.matches[0].disputed);
}

#[test]
fn local_operator_can_attach_a_verbatim_observation_outside_the_agent_tool_catalog() {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("private");
    let call = |op: &str, body: serde_json::Value| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_hexmem"))
            .arg("--root")
            .arg(&root)
            .args(["--scope", "test", op])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        writeln!(c.stdin.take().unwrap(), "{body}").unwrap();
        let out = c.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "{op}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    call("init", json!({}));
    let catalog = call("tools", json!({}));
    assert!(
        !catalog["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "observe" || t["name"] == "verify")
    );
    let decision = call(
        "remember",
        json!({"key":"decision","origin":"meeting","statement":"choose storage","source":"proposal"}),
    );
    let observed = call(
        "observe",
        json!({"key":"check","origin":"test fixture","text":"Control event observed"}),
    );
    call(
        "verify",
        json!({"subject":decision["reference"],"observation":observed["reference"]}),
    );
    let packet = call("contextualize", json!({"query":"storage"}));
    assert_eq!(
        packet["matches"][0]["verifications"][0]["record"]["basis"],
        "observed"
    );
}
