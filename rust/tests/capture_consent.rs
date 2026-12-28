use serde_json::{Value, json};
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

fn call(path: &Path, scope: &str, operation: &str, args: Value) -> Value {
    let mut c = Command::new(env!("CARGO_BIN_EXE_hexmem"))
        .arg("--root")
        .arg(path)
        .args(["--scope", scope, operation])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(c.stdin.take().unwrap(), "{args}").unwrap();
    let out = c.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{operation}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}
#[test]
fn host_restarts_with_accepted_reason_but_capture_remains_opt_in_and_scoped() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("data");
    let hm = |op, args| call(&root, "demo", op, args);
    hm("init", json!({}));
    call(&root, "other", "init", json!({}));
    let event = json!({"key":"evt","origin":"meeting","text":"Decision: use storage\nReason: easier upgrades"});
    assert_eq!(hm("source-event", event.clone()), Value::Null);
    hm("capture-policy", json!({"enabled":true}));
    assert_eq!(
        call(&root, "other", "source-event", event.clone()),
        Value::Null
    );
    let received = hm("source-event", event.clone());
    assert_eq!(received["proposals"][0]["statement"], "use storage");
    let q = json!({"query":"storage"});
    assert_eq!(hm("project-open", q.clone())["matches"], json!([]));
    let correction =
        json!({"event":received["id"],"index":0,"correction":"Use interchangeable storage"});
    let accepted = hm("accept", correction.clone());
    assert_eq!(hm("accept", correction), accepted);
    let packet = hm("task-start", q.clone());
    assert_eq!(packet["semantic"], "ready");
    let check = hm("index_status", json!({"reference":accepted["reference"]}));
    assert_eq!(check["state"], "done");
    assert_eq!(
        packet["matches"][0]["decision"]["reason"]["quote"],
        "easier upgrades"
    );
    assert_eq!(
        call(&root, "other", "project-open", q.clone())["matches"],
        json!([])
    );
    hm("capture-policy", json!({"enabled":false}));
    let mut changed = event;
    changed["key"] = json!("next");
    assert_eq!(hm("source-event", changed.clone()), Value::Null);
    hm("capture-policy", json!({"enabled":true}));
    changed["text"] = json!("Decision: fresh start");
    assert_eq!(
        hm("source-event", changed)["proposals"][0]["statement"],
        "fresh start"
    );
    assert_eq!(
        hm("project-open", q)["matches"].as_array().unwrap().len(),
        1
    );
}

#[tokio::test]
async fn granting_access_again_does_not_reenable_automatic_capture() {
    use hexmem::{Config, Engine, Rights, SourceEvent};
    let d = tempfile::tempdir().unwrap();
    let e = Engine::open(Config::new(d.path().join("private")))
        .await
        .unwrap();
    let a = e.owner();
    let p = e.principal("proxy").unwrap();
    e.set_grant(&a, "project", &p, Rights::WRITE).await.unwrap();
    e.set_capture(&a, "project", &p, true).await.unwrap();
    e.set_grant(&a, "project", &p, Rights::NONE).await.unwrap();
    e.set_grant(&a, "project", &p, Rights::WRITE).await.unwrap();
    let event = SourceEvent {
        key: "quiet".into(),
        origin: "conversation".into(),
        text: "must not be saved".into(),
    };
    assert!(
        e.source_event(&p, "project", &event)
            .await
            .unwrap()
            .is_none()
    );
}
