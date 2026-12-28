#[path = "support/binding.rs"]
mod support;
use hexmem::{Config, Engine, Rights};
use serde_json::{Value, json};
use std::{fs, process::Command};
use support::*;
#[tokio::test]
async fn manual_binding_is_private() {
    let d = home();
    let h = d.path();
    let id = target_id(h, "Other local MCP app");
    let text = setup(h, &["@Other local MCP app", "@Read only", "apply"]);
    let export = data(h).join("manual").join(&id).join("mcp.json");
    assert!(text.contains("mcp.json"));
    let entry: Value = serde_json::from_slice(&fs::read(export).unwrap()).unwrap();
    let server = &entry["mcpServers"]["hexmem"];
    assert_eq!(server["args"], json!(["connect", "--binding", id]));
    let path = std::path::Path::new(server["command"].as_str().unwrap());
    assert!(path.starts_with(data(h).join("versions")));
    let root = data(h).join("stores").join(&id);
    let db = Engine::open(Config::new(&root)).await.unwrap();
    let record = db
        .remember(
            &db.owner(),
            hexmem::Command {
                scope: id.clone(),
                key: "seed".into(),
                origin: "note".into(),
                statement: "Payroll export".into(),
                source: SAVE.into(),
                aliases: vec![],
                rationale: Some(0..SAVE.len()),
                effective_from: None,
            },
        )
        .await
        .unwrap();
    drop(db);
    let mut c = Command::new(path);
    c.env_clear()
        .envs(vars(h))
        .current_dir(h)
        .args(["connect", "--binding", &id]);
    let mut client = Wire::launch(c);
    let tools = client.rpc("tools/list", json!({}));
    assert!(
        !tools["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["name"] == "remember")
    );
    assert_eq!(client.call("remember", intent())["isError"], true);
    assert_eq!(
        client.call("forget", json!({"reference":record.reference}))["isError"],
        true
    );
    let mut foreign = record.reference.clone();
    foreign.address.scope = "foreign".into();
    assert_eq!(
        client.call("explain", json!({"reference":foreign}))["isError"],
        true
    );
    assert_eq!(
        client.tool("contextualize", json!({"query":"payroll"}))["matches"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    drop(client);
    let db = Engine::open(Config::new(&root)).await.unwrap();
    db.set_grant(
        &db.owner(),
        &id,
        &db.principal("agent").unwrap(),
        Rights::NONE,
    )
    .await
    .unwrap();
    drop(db);
    assert!(
        !command(h)
            .args(["connect", "--binding", &id])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(fs::read(h.join("bin/hexmem")).unwrap(), b"v2");
    let write = fixture_binding(h, true).await;
    let mut writer = support::client(h, &write);
    assert_eq!(
        writer.tool("remember", intent())["reference"]["revision"],
        1
    );
}
