#[path = "support/binding.rs"]
mod support;
use serde_json::{Value, json};
use std::fs;
use support::*;
#[test]
fn approval_is_not_connection() {
    let d = home();
    let h = d.path();
    let config = h.join(".claude");
    fs::create_dir(&config).unwrap();
    let settings = config.join("settings.json");
    let other = r#"{"enabledPlugins":{"different@local":true}}"#;
    fs::write(&settings, other).unwrap();
    let id = target_id(h, "Claude Code");
    let row = "@Claude Code";
    let out = setup(h, &[row, "@Save confirmed", "a"]);
    assert!(out.contains("hexmem@hexmem-local"));
    let marketplace = data(h).join("bundles").join(&id);
    let plugin = marketplace.join("plugins/hexmem");
    for path in [
        ".claude-plugin/plugin.json",
        ".mcp.json",
        "skills/hexmem-policy/SKILL.md",
        "skills/hexmem-remember/references/changes.md",
    ] {
        assert!(plugin.join(path).is_file(), "{path}");
    }
    assert!(
        marketplace
            .join(".claude-plugin/marketplace.json")
            .is_file()
    );
    assert!(!config.join("skills").exists());
    assert_eq!(fs::read_to_string(&settings).unwrap(), other);
    let status = || -> Value {
        let result = command(h).args(["doctor", "--json"]).output().unwrap();
        let v: Value = serde_json::from_slice(&result.stdout).unwrap();
        v["targets"][0].clone()
    };
    assert_eq!(status()["state"], "approval required");
    {
        let mut wire = client(h, &id);
        wire.rpc("tools/list", json!({}));
        assert!(status()["state"] != "connected");
    }
    fs::write(
        &settings,
        r#"{"enabledPlugins":{"hexmem@hexmem-local":false}}"#,
    )
    .unwrap();
    assert_ne!(dialog(h, "setup", &[row, "@Finish setup"]).0, 0);
    fs::write(
        &settings,
        r#"{"enabledPlugins":{"hexmem@hexmem-local":true}}"#,
    )
    .unwrap();
    setup(h, &[row, "@Finish setup", "apply"]);
    let mut c = client(h, &id);
    c.rpc("tools/list", json!({}));
    assert_eq!(status()["state"], "connected");
    fs::write(
        h.join(".mcp.json"),
        r#"{"mcpServers":{"hexmem":{"command":"other"}}}"#,
    )
    .unwrap();
    assert_eq!(status()["ok"], false);
}
