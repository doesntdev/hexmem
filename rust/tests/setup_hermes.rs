#[path = "support/binding.rs"]
mod support;
use serde_json::{Value, json};
use std::fs;
use support::*;

#[test]
fn existing_profiles_are_keep() {
    let d = home();
    let h = d.path();
    let base = h.join(".hermes");
    let old = "mcp_servers:\n  hexmem:\n    command: /older/hexmem\n    args: [--root, /private, --scope, legacy, hermes-mcp]\nskills:\n  auto_load: [hexmem-policy]\n";
    let skip = [
        base.clone(),
        base.join("profiles/test-a"),
        base.join("profiles/test-b"),
    ];
    for p in &skip {
        fs::create_dir_all(p).unwrap();
        fs::write(p.join("config.yaml"), old).unwrap();
    }
    let target = base.join("profiles/test-c");
    fs::create_dir_all(&target).unwrap();
    let config = target.join("config.yaml");
    let original = "# keep notes\nmodel: local\nskills:\n  auto_load: [other] # preserve\nmcp_servers:\n  existing: {command: other}\n";
    fs::write(&config, original).unwrap();
    let list = inventory(h);
    assert_eq!(
        list["targets"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|t| t["status"] == "existing")
            .count(),
        3
    );
    let row = "@Hermes / test-c";
    setup(h, &[row, "@Save confirmed", "a"]);
    let contents = fs::read_to_string(&config).unwrap();
    let doc: Value = serde_saphyr::from_str(&contents).unwrap();
    assert!(contents.contains("# preserve"));
    assert_eq!(doc["mcp_servers"]["existing"]["command"], "other");
    assert_eq!(
        doc["skills"]["auto_load"],
        json!(["hexmem-policy", "other"])
    );
    assert_eq!(doc["mcp_servers"]["hexmem"]["args"][0], "connect");
    let skills = target.join("skills/hexmem");
    for p in [
        "hexmem-recall/references/lookups.md",
        "hexmem-remember/references/changes.md",
        "hexmem-policy/SKILL.md",
    ] {
        assert!(skills.join(p).is_file());
    }
    let id = target_id(h, "Hermes / test-c");
    {
        let mut wire = client(h, &id);
        wire.rpc("tools/list", json!({}));
        assert_eq!(wire.call("remember", intent())["isError"], true);
    }
    setup(h, &[row, "@Finish setup", "a"]);
    assert_eq!(
        client(h, &id).tool("remember", intent())["reference"]["revision"],
        1
    );
    fs::write(&config, format!("{contents}owner: true\n")).unwrap();
    assert_eq!(dialog(h, "uninstall", &[row, "apply"]).0, 0);
    assert_eq!(
        fs::read_to_string(&config).unwrap(),
        format!("{original}owner: true\n")
    );
    for p in skip {
        assert_eq!(fs::read_to_string(p.join("config.yaml")).unwrap(), old);
        assert!(!p.join("skills").exists());
    }
}
