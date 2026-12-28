#[path = "support/binding.rs"]
mod support;
use hexmem::{Config, Engine, Error, Rights};
use serde_json::json;
use std::fs;
use support::*;

#[tokio::test]
async fn repair_preserves_records() {
    let d = home();
    let h = d.path();
    let row = "@Other local MCP app";
    let id = target_id(h, "Other local MCP app");
    let export = data(h).join("manual").join(&id).join("mcp.json");
    setup(h, &[row, "@Read only", "apply"]);
    let expected = fs::read(&export).unwrap();
    let root = data(h).join("stores").join(&id);
    let e = Engine::open(Config::new(&root)).await.unwrap();
    let r = e
        .remember(
            &e.owner(),
            hexmem::Command {
                scope: id.clone(),
                statement: "Keep CSV export".into(),
                origin: "rollout".into(),
                source: SAVE.into(),
                rationale: Some(0..SAVE.len()),
                key: "original".into(),
                aliases: vec![],
                effective_from: None,
            },
        )
        .await
        .unwrap();
    drop(e);
    let neighbor = export.with_file_name("owner.txt");
    fs::write(&neighbor, "owner note").unwrap();
    fs::write(&export, "customized").unwrap();
    let diagnosis = command(h).args(["doctor", "--json"]).output().unwrap();
    assert!(!diagnosis.status.success());
    assert!(!String::from_utf8_lossy(&diagnosis.stdout).contains("customized"));
    let (code, _) = dialog(h, "setup", &[row, "@Repair"]);
    assert_ne!(code, 0);
    assert_eq!(fs::read_to_string(&export).unwrap(), "customized");
    fs::remove_file(&export).unwrap();
    assert_eq!(dialog(h, "setup", &[row, "@Repair", "q"]).0, 130);
    assert!(!export.exists());
    setup(h, &[row, "@Repair", "apply"]);
    assert_eq!(fs::read(&export).unwrap(), expected);
    assert_eq!(dialog(h, "uninstall", &[row, "apply"]).0, 0);
    assert!(!export.exists());
    assert_eq!(fs::read_to_string(neighbor).unwrap(), "owner note");
    assert!(
        !command(h)
            .args(["connect", "--binding", &id])
            .output()
            .unwrap()
            .status
            .success()
    );
    setup(h, &[row, "@Read only", "apply"]);
    let mut live = client(h, &id);
    let _ = live.rpc("tools/list", json!({}));
    let doctor = command(h).args(["doctor", "--json"]).output().unwrap();
    let state: serde_json::Value = serde_json::from_slice(&doctor.stdout).unwrap();
    assert_eq!(state["targets"][0]["online"], true);
    assert!(!String::from_utf8_lossy(&doctor.stdout).contains(SAVE));
    let recall = live.tool(
        "context",
        json!({"reference":r.reference,"depth":"explain"}),
    );
    assert_eq!(recall["current"], true);
    assert_eq!(recall["reason"]["quote"], SAVE);
}

#[tokio::test]
async fn revoked_while_reviewing_cannot_be_promoted() {
    let d = home();
    let e = Engine::open(Config::new(d.path().join("store")))
        .await
        .unwrap();
    let owner = e.owner();
    let a = e.principal("agent").unwrap();
    let first = e
        .set_grant_if_current(&owner, "test", &a, 0, Rights::READ)
        .await
        .unwrap();
    assert_eq!(first, 1);
    e.set_grant(&owner, "test", &a, Rights::NONE).await.unwrap();
    assert!(matches!(
        e.set_grant_if_current(&owner, "test", &a, first, Rights::WRITE)
            .await,
        Err(Error::Conflict)
    ));
    assert!(e.check_access(&a, "test", Rights::READ).await.is_err());
    assert!(
        e.set_grant_if_current(&a, "test", &e.principal("peer").unwrap(), 0, Rights::WRITE)
            .await
            .is_err()
    );
}
