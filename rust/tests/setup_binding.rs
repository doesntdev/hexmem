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
    // A read-only actor can use owner-maintained projections without gaining writes.
    let status = client.tool(
        "index_status",
        json!({"reference":record.reference,"wait":true}),
    );
    assert_eq!(status["state"], "done");
    let packet = client.tool("contextualize", json!({"query":"payroll"}));
    assert_eq!(packet["semantic"], "ready");
    assert_eq!(
        packet["matches"][0]["decision"]["record"]["reference"],
        json!(record.reference)
    );
    assert_eq!(client.call("remember", intent())["isError"], true);
    let mut foreign = record.reference.clone();
    foreign.address.scope = "foreign".into();
    assert_eq!(
        client.call("explain", json!({"reference":foreign}))["isError"],
        true
    );
    assert_eq!(packet["matches"].as_array().unwrap().len(), 1);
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

#[test]
fn named_exports_are_private_and_leave_client_files_alone() {
    let d = home();
    let h = d.path();
    let profiles = [
        "Cursor",
        "Gemini CLI",
        "VS Code / Copilot",
        "OpenClaw",
        "Claude Desktop",
    ];
    let menu = format!("@{}", profiles.join("|"));
    setup(h, &[&menu, "@Read only", "apply"]);
    let mut ids = std::collections::BTreeSet::new();
    for label in profiles {
        let id = target_id(h, label);
        assert!(ids.insert(id.clone()));
        let dir = data(h).join("manual").join(&id);
        let config: Value =
            serde_json::from_slice(&fs::read(dir.join("mcp.json")).unwrap()).unwrap();
        let entry = if label == "OpenClaw" {
            &config["mcp"]["servers"]["hexmem"]
        } else {
            &config["mcpServers"]["hexmem"]
        };
        assert_eq!(entry["args"], json!(["connect", "--binding", id]));
        if label == "VS Code / Copilot" {
            assert_eq!(entry["type"], "stdio");
        }
        assert!(
            dir.join("skills/hexmem-recall/references/lookups.md")
                .is_file()
        );
        assert!(!dir.join("skills/hexmem-remember").exists());
        assert!(
            fs::read_to_string(dir.join("instructions.md"))
                .unwrap()
                .contains(label)
        );
    }
    for name in [".cursor", ".gemini", ".copilot", ".openclaw", ".claude"] {
        assert!(!h.join(name).exists());
    }
}

#[cfg(target_os = "linux")]
#[test]
fn sanitized_client_can_reopen_the_exact_staged_runtime() {
    let d = home();
    let h = d.path();
    let xdg = h.join("custom data");
    let row = "@Other local MCP app";
    // The installed executable can resolve its private root independently of PATH.
    setup(h, &[row, "@Read only", "a"]);
    let id = target_id(h, "Other local MCP app");
    let config = fs::read(data(h).join("manual").join(&id).join("mcp.json")).unwrap();
    let spec: Value = serde_json::from_slice(&config).unwrap();
    let mut c = Command::new(spec["mcpServers"]["hexmem"]["command"].as_str().unwrap());
    c.env_clear()
        .envs(vars(h))
        .env("XDG_DATA_HOME", &xdg)
        .current_dir(h)
        .args(["connect", "--binding", &id]);
    assert!(Wire::launch(c).rpc("tools/list", json!({}))["tools"].is_array());
    assert!(!xdg.exists());
}
