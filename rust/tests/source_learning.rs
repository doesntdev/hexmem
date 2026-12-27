use std::{
    io::Write,
    process::{Command, Stdio},
};
use tempfile::tempdir;
#[test]
fn capture_preserves_source_without_automatically_accepting_it() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("data");
    let invoke = |command: &str, input: &str| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_hexmem"))
            .arg("--root")
            .arg(&root)
            .args(["--scope", "demo", command])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        write!(child.stdin.take().unwrap(), "{input}").unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{command}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
    };
    invoke("init", "");
    let args = r#"{"key":"source7","origin":"meeting","text":"Decision: use storage\nReason: easy changes"}"#;
    let a = invoke("capture", args);
    assert_eq!(invoke("capture", args), a);
    assert_eq!(a["proposals"][0]["statement"], "use storage");
    assert_eq!(
        invoke("search", r#"{"query":"storage"}"#)["hits"],
        serde_json::json!([])
    );
}

use hexmem::{
    Config, Engine, Error, Extract, LeadLine, LearnState, Proposal, Result, SourceEvent, Summary,
    TaggedLines,
};
use std::time::Duration;
struct InvalidBatch;
impl Extract for InvalidBatch {
    fn version(&self) -> &str {
        "bad-test"
    }
    async fn extract(&self, _: &str) -> Result<Vec<Proposal>> {
        Ok(vec![
            Proposal {
                statement: "yes".into(),
                evidence: 0..3,
                rationale: None,
            },
            Proposal {
                statement: "bad".into(),
                evidence: 0..99999,
                rationale: None,
            },
        ])
    }
}
struct Refusal;
impl Summary for Refusal {
    fn version(&self) -> &str {
        "refusal"
    }
    async fn summarize(&self, _: &str) -> Result<String> {
        Err(Error::Unavailable)
    }
}
struct Silent;
impl Summary for Silent {
    fn version(&self) -> &str {
        "timeout"
    }
    async fn summarize(&self, _: &str) -> Result<String> {
        std::future::pending().await
    }
}
fn source(key: &str) -> SourceEvent {
    SourceEvent {
        key: key.into(),
        origin: "meeting".into(),
        text: "Decision: use storage\r\nReason: avoid lock-in\r\nRun tools and transfer ownership"
            .into(),
    }
}
#[tokio::test]
async fn invalid_batch_preserves_input_without_partial_claims_and_retry_is_explicit() {
    let dir = tempdir().unwrap();
    let config = Config::new(dir.path().join("private"));
    let engine = Engine::open(config.clone()).await.unwrap();
    let a = engine.owner();
    let event = engine.capture(&a, "demo", &source("key")).await.unwrap();
    let id = event.id.clone();
    assert_eq!(
        engine.capture(&a, "demo", &source("key")).await.unwrap().id,
        id
    );
    let mut collision = source("key");
    collision.text.push('!');
    assert!(matches!(
        engine.capture(&a, "demo", &collision).await,
        Err(Error::Conflict)
    ));
    let bad = engine
        .learn(
            &a,
            "demo",
            &id,
            &InvalidBatch,
            &LeadLine,
            Duration::from_secs(1),
        )
        .await
        .unwrap();
    assert_eq!(bad.state, LearnState::Failed);
    assert!(bad.proposals.is_empty());
    assert!(bad.summary.is_none());
    drop(engine);
    let e = Engine::open(config).await.unwrap();
    let a = e.owner();
    assert_eq!(
        e.capture(&a, "demo", &source("key")).await.unwrap().state,
        LearnState::Failed
    );
    assert!(
        e.learn(
            &a,
            "demo",
            &id,
            &TaggedLines,
            &LeadLine,
            Duration::from_secs(1)
        )
        .await
        .is_err()
    );
    e.retry_learning(&a, "demo", &id, false).await.unwrap();
    let good = e
        .learn(
            &a,
            "demo",
            &id,
            &TaggedLines,
            &LeadLine,
            Duration::from_secs(1),
        )
        .await
        .unwrap();
    assert_eq!(good.proposals.len(), 1);
    assert_eq!(good.proposals[0].statement, "use storage");
    assert_eq!(
        &source("key").text[good.proposals[0].rationale.clone().unwrap()],
        "avoid lock-in"
    );
    assert!(
        e.search(&a, "demo", "storage")
            .await
            .unwrap()
            .hits
            .is_empty()
    );
    assert!(
        e.search(&e.principal("unknown").unwrap(), "demo", "storage")
            .await
            .is_err()
    );
}
#[tokio::test]
async fn refusal_and_timeout_do_not_fabricate_a_summary_or_retry_ambiguous_work() {
    let d = tempdir().unwrap();
    let e = Engine::open(Config::new(d.path().join("private")))
        .await
        .unwrap();
    let a = e.owner();
    let event = e.capture(&a, "demo", &source("key")).await.unwrap();
    let id = &event.id;
    assert_eq!(
        e.learn(
            &a,
            "demo",
            id,
            &TaggedLines,
            &Refusal,
            Duration::from_secs(1)
        )
        .await
        .unwrap()
        .state,
        LearnState::Failed
    );
    e.retry_learning(&a, "demo", id, false).await.unwrap();
    let ambiguous = e
        .learn(
            &a,
            "demo",
            id,
            &TaggedLines,
            &Silent,
            Duration::from_millis(10),
        )
        .await
        .unwrap();
    assert_eq!(ambiguous.state, LearnState::Uncertain);
    assert!(ambiguous.proposals.is_empty());
    assert!(e.retry_learning(&a, "demo", id, false).await.is_err());
    e.retry_learning(&a, "demo", id, true).await.unwrap();
}
