//! Exercise independent stdio processes, not an in-process copy of their handlers.
#![cfg(target_os = "linux")]
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, ChildStdout, Command, Stdio},
};

fn launch(home: &Path, scope: &str, operation: &str) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_hexmem"));
    c.env("HERMES_HOME", home)
        .arg("--root")
        .arg(home.join("hexmem"))
        .args(["--scope", scope, operation]);
    c
}
fn bootstrap(home: &Path, scope: &str) {
    let out = launch(home, scope, "init").output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
struct Client {
    proc: Child,
    reader: BufReader<ChildStdout>,
}
impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.proc.kill();
        let _ = self.proc.wait();
    }
}
impl Client {
    fn start(home: &Path, scope: &str) -> Self {
        let mut proc = launch(home, scope, "hermes-mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let reader = BufReader::new(proc.stdout.take().unwrap());
        Self { proc, reader }
    }
    fn initialize(&mut self) {
        let init=self.request("initialize",json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"concurrent","version":"1"}}));
        assert_eq!(init["serverInfo"]["name"], "hexmem");
        writeln!(
            self.proc.stdin.as_mut().unwrap(),
            "{}",
            json!({"jsonrpc":"2.0","method":"notifications/initialized"})
        )
        .unwrap();
        assert_eq!(
            self.request("tools/list", json!({}))["tools"]
                .as_array()
                .unwrap()
                .len(),
            16
        );
    }
    fn request(&mut self, method: &str, params: Value) -> Value {
        let msg = json!({"jsonrpc":"2.0","method":method,"params":params,"id":1});
        writeln!(self.proc.stdin.as_mut().unwrap(), "{msg}").unwrap();
        let mut line = String::new();
        assert!(
            self.reader.read_line(&mut line).unwrap() > 0,
            "MCP client exited before {method}"
        );
        let response: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(response["id"], 1);
        response["result"].clone()
    }
    fn tool(&mut self, name: &str, arguments: Value) -> Value {
        let reply = self.request("tools/call", json!({"name":name,"arguments":arguments}));
        assert_eq!(reply["isError"], false, "{reply}");
        serde_json::from_str(reply["content"][0]["text"].as_str().unwrap()).unwrap()
    }
    fn close(mut self) {
        drop(self.proc.stdin.take());
        assert!(self.proc.wait().unwrap().success());
    }
}
#[test]
fn handshake_with_a_closed_input_must_return_the_tool_catalog() {
    let root = tempfile::tempdir().unwrap();
    let h = root.path();
    bootstrap(h, "one");
    let mut proc = launch(h, "one", "hermes-mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut pipe = proc.stdin.take().unwrap();
    for msg in [
        json!({"jsonrpc":"2.0","method":"initialize","id":1,"params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"client","version":"1"}}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
    ] {
        writeln!(pipe, "{msg}").unwrap();
    }
    drop(pipe);
    let reply = proc.wait_with_output().unwrap();
    assert!(
        reply.status.success(),
        "{}",
        String::from_utf8_lossy(&reply.stderr)
    );
    let out = String::from_utf8(reply.stdout).unwrap();
    let tools: Value = serde_json::from_str(out.lines().nth(1).unwrap()).unwrap();
    assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 16);
}
#[test]
fn blink_follows_hermes_owner_handoff_not_the_stdio_client() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    bootstrap(home, "one");
    let mut owner = Client::start(home, "one");
    owner.initialize();
    let mut peer = Client::start(home, "one");
    peer.initialize();
    let receipt = peer.tool(
        "remember",
        json!({"key":"trip", "statement":"automobile", "origin":"test", "source":"fleet"}),
    );
    let wait = json!({"reference":receipt["reference"], "wait":true});
    assert_eq!(owner.tool("index_status", wait)["state"], "done");
    let query = json!({"query":"car"});
    let packet = peer.tool("contextualize", query.clone());
    assert_eq!(packet["semantic"], "ready");
    assert_eq!(
        packet["matches"][0]["decision"]["record"]["reference"],
        receipt["reference"]
    );
    owner.close();
    let edit = peer.tool("revise", json!({"key":"edited", "expected":receipt["reference"], "statement":"automobile", "origin":"test", "source":"fleet updated"}));
    let wait = json!({"reference":edit["reference"], "wait":true});
    assert_eq!(peer.tool("index_status", wait)["state"], "done");
    assert_eq!(
        peer.tool("contextualize", query)["matches"][0]["decision"]["record"]["reference"],
        edit["reference"]
    );
    peer.close();
}

#[test]
fn concurrent_clients_share_one_store_and_survive_owner_exit() {
    let home = tempfile::tempdir().unwrap();
    let h = home.path();
    bootstrap(h, "one");
    let mut primary = Client::start(h, "one");
    primary.initialize();
    let mut peer = Client::start(h, "one");
    peer.initialize();
    let body = json!({"key":"a","statement":"portable decision","origin":"test","source":"Reason: portability","quote":"portability"});
    let saved = peer.tool("remember", body.clone());
    let r = &saved["reference"];
    assert_eq!(r["address"]["scope"], "one");
    assert_eq!(
        primary.tool("search", json!({"query":"decision"}))["hits"],
        json!([r])
    );
    let c = peer.tool("context", json!({"reference":r,"depth":"resolve"}));
    assert_eq!(
        peer.tool("expand", json!({"cursor":c["cursor"],"depth":"inspect"}))["passage"],
        "portability"
    );
    let bad = peer.request(
        "tools/call",
        json!({"name":"search","arguments":{"scope":"other","query":"decision"}}),
    );
    assert_eq!(bad["isError"], true);
    primary.close();
    assert_eq!(peer.tool("remember", body), saved);
    assert_eq!(
        peer.tool("explain", json!({"reference":r}))["reason"]["quote"],
        "portability"
    );
    let mut late = Client::start(h, "one");
    late.initialize();
    peer.proc.kill().unwrap();
    peer.proc.wait().unwrap();
    assert_eq!(
        late.tool("search", json!({"query":"decision"}))["hits"],
        json!([r])
    );
    late.close();
    assert!(launch(h, "one", "init").output().unwrap().status.success());
}
#[test]
fn rejects_foreign_home_and_scope_and_refuses_to_take_over_an_exclusive_store() {
    let h = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    bootstrap(h.path(), "one");
    let out = launch(h.path(), "one", "hermes-mcp")
        .env("HERMES_HOME", other.path())
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(!other.path().join("hexmem").exists());
    assert!(
        !launch(h.path(), "one", "hermes-mcp")
            .env_remove("HERMES_HOME")
            .output()
            .unwrap()
            .status
            .success()
    );
    let mut owner = Client::start(h.path(), "one");
    owner.initialize();
    assert!(
        !launch(h.path(), "different", "hermes-mcp")
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(
        !launch(h.path(), "one", "mcp")
            .output()
            .unwrap()
            .status
            .success()
    );
    owner.close();
    let mut raw = launch(h.path(), "one", "mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let reader = BufReader::new(raw.stdout.take().unwrap());
    let mut exclusive = Client { proc: raw, reader };
    exclusive.initialize();
    assert!(
        !launch(h.path(), "one", "hermes-mcp")
            .output()
            .unwrap()
            .status
            .success()
    );
    exclusive.close();
}
#[test]
fn concurrent_startup_is_scoped_even_with_the_same_memory_key() {
    let h = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    bootstrap(h.path(), "a");
    bootstrap(other.path(), "b");
    let mut group: Vec<_> = (0..4).map(|_| Client::start(h.path(), "a")).collect();
    let mut foreign = Client::start(other.path(), "b");
    foreign.initialize();
    for client in &mut group {
        client.initialize();
    }
    let r = group[0].tool(
        "remember",
        json!({"key":"k","statement":"private alpha","source":"a","origin":"test"}),
    );
    assert_eq!(
        foreign.tool("search", json!({"query":"alpha"}))["hits"],
        json!([])
    );
    let foreign_ref = foreign.tool(
        "remember",
        json!({"key":"k","statement":"private beta","source":"b","origin":"test"}),
    );
    assert_ne!(r["reference"], foreign_ref["reference"]);
    for mut client in group {
        assert_eq!(
            client.tool("search", json!({"query":"alpha"}))["hits"],
            json!([r["reference"]])
        );
        assert!(
            client.request(
                "tools/call",
                json!({"name":"explain","arguments":{"reference":foreign_ref["reference"]}})
            )["isError"]
                .as_bool()
                .unwrap()
        );
        client.close();
    }
    foreign.close();
}

#[test]
fn rejects_a_symlink_or_non_private_directory_and_never_grants_a_missing_scope() {
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };
    let h = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    bootstrap(h.path(), "one");
    assert!(
        !launch(h.path(), "ungranted", "hermes-mcp")
            .output()
            .unwrap()
            .status
            .success()
    );
    let root = h.path().join("hexmem");
    symlink(&root, other.path().join("hexmem")).unwrap();
    assert!(
        !launch(other.path(), "one", "hermes-mcp")
            .output()
            .unwrap()
            .status
            .success()
    );
    fs::set_permissions(&root, fs::Permissions::from_mode(0o750)).unwrap();
    assert!(
        !launch(h.path(), "one", "hermes-mcp")
            .output()
            .unwrap()
            .status
            .success()
    );
}
#[test]
fn catalog_distinguishes_reads_writes_and_irreversible_withdrawal() {
    let h = tempfile::tempdir().unwrap();
    bootstrap(h.path(), "one");
    let mut client = Client::start(h.path(), "one");
    client.initialize();
    let catalog = client.request("tools/list", json!({}));
    for t in catalog["tools"].as_array().unwrap() {
        let name = t["name"].as_str().unwrap();
        let meta = &t["annotations"];
        let writes = matches!(
            name,
            "remember" | "revise" | "link" | "capture" | "accept" | "forget"
        );
        assert_eq!(meta["readOnlyHint"], !writes, "{name}");
        assert_eq!(meta["openWorldHint"], false, "{name}");
        if name == "forget" {
            assert_eq!(meta["destructiveHint"], true);
        }
    }
    client.close();
}
#[test]
fn home_changes_never_rebind_a_live_stdio_process_to_someone_elses_data() {
    use std::fs;
    let h = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    bootstrap(h.path(), "one");
    bootstrap(other.path(), "one");
    let mut owner = Client::start(h.path(), "one");
    owner.initialize();
    let mut peer = Client::start(h.path(), "one");
    peer.initialize();
    let mut third = Client::start(other.path(), "one");
    third.initialize();
    third.tool(
        "remember",
        json!({"key":"x","origin":"other","source":"foreign","statement":"private foreign"}),
    );
    third.close();
    owner.close();
    fs::rename(h.path().join("hexmem"), h.path().join("previous")).unwrap();
    fs::rename(other.path().join("hexmem"), h.path().join("hexmem")).unwrap();
    let reply = peer.request(
        "tools/call",
        json!({"name":"search","arguments":{"query":"foreign"}}),
    );
    assert_eq!(
        reply["isError"], true,
        "the old home must not open a replacement root"
    );
    peer.close();
}
