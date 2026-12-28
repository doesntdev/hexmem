//! The setup command must run before the scoped command parser and engine.
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{fs, path::Path, process::Command};

fn run(home: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_hexmem"))
        .current_dir(home)
        .env_clear()
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("LOCALAPPDATA", home.join("Local"))
        .env("APPDATA", home.join("Roaming"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn preview_without_init() {
    let d = tempfile::tempdir().unwrap();
    let home = d.path();
    let result = run(home, &["setup", "--dry-run", "--json"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let report: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["embedding"]["model"], "minishlab/blink-8M-int8");
    assert_eq!(report["embedding"]["dimensions"], 256);
    let info = run(home, &["model-info"]);
    assert!(info.status.success());
    let notices = String::from_utf8(info.stdout).unwrap();
    assert!(notices.contains(report["embedding"]["revision"].as_str().unwrap()));
    assert!(notices.contains("MIT License"));
    let files = report["kit"].as_object().unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("agents/project");
    let mut pending = vec![root.clone()];
    let mut count = 0;
    while let Some(p) = pending.pop() {
        if p.is_dir() {
            pending.extend(fs::read_dir(&p).unwrap().map(|e| e.unwrap().path()));
            continue;
        }
        let rel = p
            .strip_prefix(&root)
            .unwrap()
            .to_str()
            .unwrap()
            .replace('\\', "/");
        let digest = format!("{:x}", Sha256::digest(fs::read(&p).unwrap()));
        assert_eq!(files[&rel], digest);
        count += 1;
    }
    assert!(count >= 5);
    assert_eq!(files.len(), count);
    assert!(run(home, &["setup", "--dry-run"]).status.success());
    assert!(!run(home, &["tools"]).status.success());
    let legacy = run(home, &["--root", "unused", "--scope", "demo", "tools"]);
    assert!(legacy.status.success());
    let tools: Value = serde_json::from_slice(&legacy.stdout).unwrap();
    assert_eq!(tools["tools"].as_array().unwrap().len(), 16);
    assert_eq!(run(home, &["setup"]).status.code(), Some(2));
    assert_eq!(run(home, &["setup", "--yes"]).status.code(), Some(2));
    assert_eq!(fs::read_dir(home).unwrap().count(), 0);
}

#[test]
fn never_follow_relative_profile_overrides() {
    let d = tempfile::tempdir().unwrap();
    let h = d.path();
    let result = Command::new(env!("CARGO_BIN_EXE_hexmem"))
        .env_clear()
        .current_dir(h)
        .env("HOME", h)
        .env("USERPROFILE", h)
        .env("LOCALAPPDATA", h.join("Local"))
        .env("CODEX_HOME", "../unexpected")
        .args(["setup", "--dry-run"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert_eq!(fs::read_dir(h).unwrap().count(), 0);
}
