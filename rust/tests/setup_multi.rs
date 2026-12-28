#[path = "support/binding.rs"]
mod support;
use serde_json::Value;
use std::fs;
use support::*;
#[test]
fn two_selected_one_untouched() {
    let d = home();
    let h = d.path();
    for dir in [".codex", ".config/opencode", ".hermes"] {
        fs::create_dir_all(h.join(dir)).unwrap();
    }
    let hermes = h.join(".hermes/config.yaml");
    fs::write(&hermes, "owner: unchanged\n").unwrap();
    let cfg = h.join(".config/opencode/opencode.jsonc");
    let original = "{\n// owner note\n\"mcp\":{\"other\":{\"type\":\"local\",\"command\":[\"other\"]},},\n\"permissions\":[],\n}";
    fs::write(&cfg, original).unwrap();
    let row = "@Codex CLI|OpenCode";
    setup(
        h,
        &[
            row,
            "@Choose separately",
            "@Read only",
            "@Save when I ask",
            "a",
        ],
    );
    let saved = fs::read_to_string(&cfg).unwrap();
    assert!(saved.contains("// owner note"));
    let parsed: Value =
        jsonc_parser::parse_to_ast(&saved, &Default::default(), &Default::default())
            .unwrap()
            .value
            .unwrap()
            .into();
    let codex = h.join(".codex/config.toml");
    let doc = fs::read_to_string(&codex)
        .unwrap()
        .parse::<toml_edit::DocumentMut>()
        .unwrap();
    let cmd = &parsed["mcp"]["hexmem"]["command"];
    assert_eq!(
        cmd[0],
        doc["mcp_servers"]["hexmem"]["command"].as_str().unwrap()
    );
    assert_eq!(cmd[1], "connect");
    assert_ne!(cmd[3], target_id(h, "Codex CLI"));
    for label in ["Codex CLI", "OpenCode"] {
        assert!(
            data(h)
                .join("stores")
                .join(target_id(h, label))
                .join("hexmem.db")
                .is_file()
        );
    }
    assert_eq!(parsed["permissions"][0]["effect"], "ask");
    assert!(!h.join(".codex/skills/hexmem-remember").exists());
    assert!(
        h.join(".config/opencode/skills/hexmem-recall/SKILL.md")
            .exists()
    );
    let versions = data(h).join("versions");
    assert_eq!(fs::read_dir(&versions).unwrap().count(), 1);
    setup(h, &[row, "@Keep", "@Keep"]);
    assert_eq!(fs::read_to_string(&cfg).unwrap(), saved);
    assert_eq!(fs::read_dir(versions).unwrap().count(), 1);
    assert_eq!(fs::read_to_string(&hermes).unwrap(), "owner: unchanged\n");
    fs::write(
        h.join("opencode.json"),
        r#"{"mcp":{"hexmem":{"type":"local","command":["other"]}}}"#,
    )
    .unwrap();
    let result = command(h).args(["doctor", "--json"]).output().unwrap();
    assert!(!result.status.success());
    let status: Value = serde_json::from_slice(&result.stdout).unwrap();
    let failed: Vec<_> = status["targets"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["ok"] == false)
        .collect();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0]["name"], "OpenCode");
    assert_eq!(dialog(h, "uninstall", &["@OpenCode", "apply"]).0, 0);
    assert_eq!(fs::read_to_string(cfg).unwrap(), original);
    assert!(codex.is_file());
}

#[test]
fn one_policy_can_cover_multiple_new_targets_without_sharing_memory() {
    let d = home();
    let h = d.path();
    for dir in [".codex", ".config/opencode"] {
        fs::create_dir_all(h.join(dir)).unwrap();
    }
    let output = setup(h, &["@Codex CLI|OpenCode", "@Read only", "d", "apply"]);
    assert!(output.contains("config.toml"));
    assert!(output.contains("opencode.jsonc"));
    let codex = target_id(h, "Codex CLI");
    let open = target_id(h, "OpenCode");
    assert_ne!(codex, open);
    for id in [&codex, &open] {
        let mut c = client(h, id);
        assert_eq!(c.call("remember", intent())["isError"], true);
    }
    assert!(!h.join(".config/opencode/skills/hexmem-remember").exists());
}

#[test]
fn later_open_code_keys_are_not_made_invalid_by_removal() {
    let d = home();
    let h = d.path();
    let dir = h.join(".config/opencode");
    fs::create_dir_all(&dir).unwrap();
    let cfg = dir.join("opencode.json");
    fs::write(&cfg, "{\"mcp\":{}}\n").unwrap();
    setup(h, &["@OpenCode", "@Read only", "a"]);
    let text = fs::read_to_string(&cfg).unwrap().replace(
        "\n}}",
        "\n,\"later\":{\"type\":\"local\",\"command\":[\"tool\"]}}}",
    );
    assert!(text.contains("later"));
    fs::write(&cfg, &text).unwrap();
    assert_ne!(dialog(h, "uninstall", &["@OpenCode"]).0, 0);
    assert_eq!(fs::read_to_string(cfg).unwrap(), text);
}
