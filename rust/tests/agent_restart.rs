//! An independent wire client. No reuse of tool DTOs or the engine in this test.
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, Command, Stdio},
};

fn binary(path: &Path, op: &str) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hexmem"));
    cmd.arg("--root").arg(path).args(["--scope", "hexmem", op]);
    cmd
}
struct Client {
    child: Child,
    out: BufReader<std::process::ChildStdout>,
    id: i64,
}
impl Client {
    fn new(path: &Path) -> Self {
        Self::launch(binary(path, "mcp"))
    }
    fn launch(mut command: Command) -> Self {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let out = BufReader::new(child.stdout.take().unwrap());
        let mut me = Self { child, out, id: 0 };
        let init=me.call("initialize",json!({"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"hexmem-test","version":"1"}}));
        assert_eq!(init["protocolVersion"], "2025-06-18");
        me.write(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
        me
    }
    fn write(&mut self, v: Value) {
        writeln!(self.child.stdin.as_mut().unwrap(), "{v}").unwrap();
    }
    fn call(&mut self, name: &str, params: Value) -> Value {
        self.id += 1;
        self.write(json!({"jsonrpc":"2.0","method":name,"params":params,"id":self.id}));
        let mut line = String::new();
        self.out.read_line(&mut line).unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["id"], self.id);
        assert!(v.get("error").is_none(), "{v}");
        v["result"].clone()
    }
    fn tool(&mut self, name: &str, args: Value) -> Value {
        let result = self.call("tools/call", json!({"name":name,"arguments":args}));
        assert_eq!(result["isError"], false, "{result}");
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
    }
    fn close(mut self) {
        drop(self.child.stdin.take());
        assert!(self.child.wait().unwrap().success());
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn model_enabled_session_indexes_both_the_startup_backlog_and_new_commits() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("private");
    assert!(binary(&path, "init").output().unwrap().status.success());
    let mut first = Client::new(&path);
    let old=first.tool("remember",json!({"statement":"storage","key":"old","origin":"user","source":"swap it","quote":"swap it"}));
    first.close();
    let model = d.path().join("model");
    std::fs::write(
        &model,
        "storage 1 0\npersistence 1 0\narchive 0 1\nrecords 0 1",
    )
    .unwrap();
    let mut launch = binary(&path, "mcp");
    launch.arg("--embeddings").arg(&model);
    let mut c = Client::launch(launch);
    for (key, query, expected) in [
        ("old", "persistence", "swap it"),
        ("new", "records", "audit trail"),
    ] {
        let receipt = if key == "old" {
            old.clone()
        } else {
            c.tool("remember",json!({"key":key,"statement":"archive","origin":"meeting","source":expected,"quote":expected}))
        };
        let status = c.tool(
            "index_status",
            json!({"reference":receipt["reference"],"wait":true}),
        );
        assert_eq!(status["state"], "done");
        let packet = c.tool("contextualize", json!({"query":query}));
        assert_eq!(
            packet["matches"][0]["decision"]["reason"]["quote"],
            expected
        );
    }
    c.close();
}
#[test]
fn a_new_client_recovers_the_original_reason_then_corrects_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("private");
    assert!(binary(&path, "init").output().unwrap().status.success());
    let mut c = Client::new(&path);
    let tools = c.call("tools/list", json!({}));
    for name in [
        "remember", "search", "recall", "explain", "inspect", "revise",
    ] {
        assert!(
            tools["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["name"] == name && t["inputSchema"]["type"] == "object")
        );
    }
    let invalid = c.call(
        "tools/call",
        json!({
            "name":"remember", "arguments":{
                "key":"msg7", "statement":"Not a recorded motive", "origin":"owner",
                "source":"No evidence.", "quote":"faster"
            }
        }),
    );
    assert_eq!(invalid["isError"], true);
    c.write(json!({"jsonrpc":"2.0", "method":"tools/call", "params":{
        "name":"remember", "arguments":{
            "key":"msg7", "statement":"Do not accept notifications", "origin":"owner",
            "source":"Not a request."
        }
    }}));
    let r=c.tool("remember",json!({"key":"msg7","statement":"Use replaceable storage services","origin":"owner","source":"Because — so we can swap or build our own.","quote":"so we can swap or build our own","effective_from":100}));
    c.close();
    let mut c = Client::new(&path);
    let found = c.tool("search", json!({"query":"why replaceable storage?"}));
    let reference = &found["hits"][0];
    assert_eq!(reference, &r["reference"]);
    let packet = c.tool("explain", json!({"reference":reference}));
    let citation = &packet["reason"]["citation"];
    let excerpt = c.tool("inspect", json!({"citation":citation}));
    assert_eq!(excerpt["text"], "so we can swap or build our own");
    let rejected = c.call(
        "tools/call",
        json!({"name":"search","arguments":{"scope":"foreign","query":"storage"}}),
    );
    assert_eq!(rejected["isError"], true);
    let mut tampered = reference.clone();
    tampered["address"]["scope"] = json!("foreign");
    assert_eq!(
        c.call(
            "tools/call",
            json!({"name":"explain","arguments":{"reference":tampered}})
        )["isError"],
        true
    );
    let revised=c.tool("revise",json!({"expected":reference,"key":"edit","origin":"owner","statement":"Corrected decision","source":"Updated.","effective_from":100}));
    assert_eq!(revised["reference"]["revision"], 2);
    let corrected = c.tool("explain", json!({"reference":revised["reference"]}));
    assert_eq!(corrected["reason"]["status"], "unknown");
    let old = c.tool("inspect", json!({"citation":citation}));
    assert_eq!(old["text"], "so we can swap or build our own");
    c.close();
    let mut cli = binary(&path, "recall")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(cli.stdin.take().unwrap(),"{}",json!({"id":reference["address"]["id"],"effective":100,"known":packet["record"]["recorded_at"]})).unwrap();
    let result = cli.wait_with_output().unwrap();
    assert!(result.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&result.stdout).unwrap()["statement"],
        "Use replaceable storage services"
    );
}
