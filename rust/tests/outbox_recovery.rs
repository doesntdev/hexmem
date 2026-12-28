mod support;
use std::io::Write;
use std::process::{Command, Stdio};
use support::{decision, open};
use tempfile::tempdir;

#[test]
fn cli_reports_a_committed_job_even_after_the_writer_exits() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("data");
    let invoke = |verb: &str, arg: &str| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_hexmem"))
            .arg("--root")
            .arg(&path)
            .args(["--scope", "demo", "--no-embeddings", verb])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        write!(child.stdin.take().unwrap(), "{arg}").unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "{verb}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    invoke("init", "");
    let receipt = invoke(
        "remember",
        r#"{"key":"lost-reply","statement":"Storage","origin":"test","source":"text"}"#,
    );
    let pending = invoke("jobs", "{}");
    assert_eq!(pending[0]["reference"], receipt["reference"]);
    assert_eq!(pending[0]["state"], "pending");
}

use hexmem::{Error, JobState, Outcome, Resolution, Rights};
use std::time::Duration;
const LEASE: Duration = Duration::from_secs(60);

#[tokio::test]
async fn restart_reclaims_safe_work_but_quarantines_possible_external_effects() {
    let dir = tempdir().unwrap();
    let e = open(&dir).await;
    let a = e.owner();
    let first = e.remember(&a, decision()).await.unwrap();
    let c = e.claim(&a, "hexmem", LEASE).await.unwrap().unwrap();
    assert_eq!(c.reference(), &first.reference);
    drop(e);
    let e = open(&dir).await;
    let a = e.owner();
    let next = e.claim(&a, "hexmem", LEASE).await.unwrap().unwrap();
    assert_eq!(next.reference(), c.reference());
    assert!(e.finish(&a, &c, Outcome::Done).await.is_err());
    e.dispatch(&a, &next).await.unwrap();
    drop(e);
    let e = open(&dir).await;
    let a = e.owner();
    assert!(e.claim(&a, "hexmem", LEASE).await.unwrap().is_none());
    assert_eq!(
        e.jobs(&a, "hexmem").await.unwrap()[0].state,
        JobState::Uncertain
    );
    assert!(
        e.resolve_job(&a, &first.reference, Resolution::Retry)
            .await
            .is_err()
    );
    e.resolve_job(&a, &first.reference, Resolution::ConfirmedNotSent)
        .await
        .unwrap();
    let c = e.claim(&a, "hexmem", LEASE).await.unwrap().unwrap();
    e.finish(&a, &c, Outcome::Done).await.unwrap();
    assert!(e.claim(&a, "hexmem", LEASE).await.unwrap().is_none());
    assert_eq!(e.jobs(&a, "hexmem").await.unwrap()[0].attempts, 3);
}
#[tokio::test]
async fn expired_revised_and_revoked_claims_cannot_publish() {
    let dir = tempdir().unwrap();
    let e = open(&dir).await;
    let a = e.owner();
    let w = e.principal("worker").unwrap();
    e.set_grant(&a, "hexmem", &w, Rights::ADMIN).await.unwrap();
    let first = e.remember(&a, decision()).await.unwrap();
    let c = e
        .claim(&a, "hexmem", Duration::from_micros(1))
        .await
        .unwrap()
        .unwrap();
    std::thread::sleep(Duration::from_millis(2));
    let c2 = e.claim(&w, "hexmem", LEASE).await.unwrap().unwrap();
    assert!(matches!(
        e.finish(&a, &c, Outcome::Done).await,
        Err(Error::Conflict)
    ));
    e.set_grant(&a, "hexmem", &w, Rights::NONE).await.unwrap();
    assert!(matches!(
        e.finish(&w, &c2, Outcome::Done).await,
        Err(Error::NotFound)
    ));
    e.set_grant(&a, "hexmem", &w, Rights::ADMIN).await.unwrap();
    assert!(matches!(
        e.finish(&w, &c2, Outcome::Done).await,
        Err(Error::Conflict)
    ));
    let mut cmd = decision();
    cmd.key = "correct".into();
    let r = e.revise(&a, &first.reference, cmd).await.unwrap();
    let c = e.claim(&a, "hexmem", LEASE).await.unwrap().unwrap();
    assert_eq!(c.reference(), &r.reference);
    e.finish(&a, &c, Outcome::Failed).await.unwrap();
    assert!(e.claim(&a, "hexmem", LEASE).await.unwrap().is_none());
    e.resolve_job(&a, &r.reference, Resolution::Retry)
        .await
        .unwrap();
    let c = e.claim(&a, "hexmem", LEASE).await.unwrap().unwrap();
    e.finish(&a, &c, Outcome::Failed).await.unwrap();
    e.resolve_job(&a, &r.reference, Resolution::DeadLetter)
        .await
        .unwrap();
    assert!(
        e.jobs(&a, "hexmem")
            .await
            .unwrap()
            .iter()
            .any(|j| j.state == JobState::Dead)
    );
}
#[tokio::test]
async fn one_signal_can_drain_a_bounded_batch_without_idle_scans() {
    let d = tempdir().unwrap();
    let e = open(&d).await;
    let a = e.owner();
    let mut events = e.work_events();
    e.remember(&a, decision()).await.unwrap();
    let mut c = decision();
    c.key = "second".into();
    e.remember(&a, c).await.unwrap();
    assert!(events.has_changed().unwrap());
    events.borrow_and_update();
    assert_eq!(
        e.drain(&a, "hexmem", 1, |_| async { Outcome::Done })
            .await
            .unwrap(),
        1
    );
    assert!(events.has_changed().unwrap());
    events.borrow_and_update();
    assert_eq!(
        e.drain(&a, "hexmem", 8, |_| async { Outcome::Done })
            .await
            .unwrap(),
        1
    );
    assert!(!events.has_changed().unwrap());
}
