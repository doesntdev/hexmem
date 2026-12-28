#[path = "support/binding.rs"]
mod support;
use std::fs;
use support::*;
use toml_edit::DocumentMut;
#[test]
fn codex_effective_target() {
    let d = home();
    let h = d.path();
    let c = h.join(".codex");
    let second = h.join("unselected");
    fs::create_dir(&c).unwrap();
    fs::create_dir(&second).unwrap();
    let config = c.join("config.toml");
    let original = "# all comments must stay\n[mcp_servers.other]\ncommand = 'other'\n";
    fs::write(&config, original).unwrap();
    fs::write(second.join("config.toml"), "owner").unwrap();
    let instructions = c.join("AGENTS.override.md");
    fs::write(&instructions, "Keep this rule.\n").unwrap();
    let row = "@Codex CLI";
    let (code, _) = dialog(h, "setup", &[row, "@Save when I ask", "q"]);
    assert_eq!(code, 130);
    assert!(!data(h).exists());
    assert_eq!(fs::read_to_string(&config).unwrap(), original);
    setup(h, &[row, "@Save when I ask", "a"]);
    let saved = fs::read_to_string(&config).unwrap();
    assert!(saved.starts_with(original));
    let parsed = saved.parse::<DocumentMut>().unwrap();
    let entry = &parsed["mcp_servers"]["hexmem"];
    assert_eq!(
        entry["tools"]["revise"]["approval_mode"].as_str(),
        Some("prompt")
    );
    assert!(std::path::Path::new(entry["command"].as_str().unwrap()).is_absolute());
    assert!(!c.join("AGENTS.md").exists());
    assert!(
        c.join("skills/hexmem-remember/references/changes.md")
            .exists()
    );
    assert!(!h.join(".agents").exists());
    assert_eq!(
        fs::read_to_string(second.join("config.toml")).unwrap(),
        "owner"
    );
    let clash = h.join(".agents/skills/hexmem-recall");
    fs::create_dir_all(&clash).unwrap();
    fs::write(clash.join("SKILL.md"), "other").unwrap();
    assert!(!command(h).arg("doctor").output().unwrap().status.success());
    let (code, _) = dialog(h, "setup", &[row, "@Repair"]);
    assert_ne!(code, 0);
    assert_eq!(fs::read_to_string(&config).unwrap(), saved);
    fs::write(
        &config,
        format!("{saved}\n[profiles.unrelated]\nmodel='local'\n"),
    )
    .unwrap();
    assert_eq!(dialog(h, "uninstall", &[row, "a"]).0, 0);
    assert_eq!(
        fs::read_to_string(config).unwrap(),
        format!("{original}\n[profiles.unrelated]\nmodel='local'\n")
    );
    assert_eq!(
        fs::read_to_string(instructions).unwrap(),
        "Keep this rule.\n"
    );
}

#[test]
fn do_not_admit_writes_after_guidance_changes() {
    let d = home();
    let h = d.path();
    let dir = h.join(".codex");
    fs::create_dir(&dir).unwrap();
    setup(h, &["@Codex CLI", "@Save when I ask", "a"]);
    let id = target_id(h, "Codex CLI");
    {
        let mut c = client(h, &id);
        c.rpc("tools/list", serde_json::json!({}));
    }
    setup(h, &["@Codex CLI", "@Finish setup", "a"]);
    let mut c = client(h, &id);
    let result = c.tool("remember", intent());
    assert_eq!(result["reference"]["revision"], 1);
    let cfg = dir.join("config.toml");
    let text = fs::read_to_string(&cfg).unwrap();
    fs::write(&cfg, text.replace("prompt", "auto")).unwrap();
    let mut changed = intent();
    changed["key"] = serde_json::json!("new");
    assert_eq!(c.call("remember", changed)["isError"], true);
    assert_eq!(
        c.tool("search", serde_json::json!({"query":"CSV"}))["hits"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn user_keys_inside_our_table_are_never_reparented() {
    let d = home();
    let h = d.path();
    let dir = h.join(".codex");
    fs::create_dir(&dir).unwrap();
    setup(h, &["@Codex CLI", "@Read only", "a"]);
    let cfg = dir.join("config.toml");
    let text = fs::read_to_string(&cfg).unwrap() + "startup_timeout_sec = 48\n";
    fs::write(&cfg, &text).unwrap();
    assert_ne!(dialog(h, "uninstall", &["@Codex CLI"]).0, 0);
    assert_eq!(fs::read_to_string(cfg).unwrap(), text);
}
