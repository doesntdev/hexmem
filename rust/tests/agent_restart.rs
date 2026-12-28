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

fn oneshot(path: &Path, operation: &str, input: Value) -> Value {
    let mut child = binary(path, operation)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(child.stdin.take().unwrap(), "{input}").unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn blink_works_from_one_shot_cli_without_an_installed_service() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("private");
    assert!(binary(&path, "init").output().unwrap().status.success());
    let saved = oneshot(
        &path,
        "remember",
        json!({"key":"car", "origin":"fleet", "source":"travel", "statement":"automobile"}),
    );
    let status = oneshot(
        &path,
        "index_status",
        json!({"reference":saved["reference"]}),
    );
    assert_eq!(status["state"], "done");
    let query = json!({"query":"car"});
    assert_eq!(oneshot(&path, "search", query.clone())["hits"], json!([]));
    let view = oneshot(&path, "contextualize", query);
    assert_eq!(view["semantic"], "ready");
    assert_eq!(
        view["matches"][0]["decision"]["record"]["reference"],
        saved["reference"]
    );
    let staged = oneshot(&path, "stage", json!({}));
    assert_eq!(
        staged["staging"]["generation"]["space"]["model"],
        "minishlab/blink-8M-int8"
    );
    assert_eq!(oneshot(&path, "activate", json!({}))["active"], true);
    assert!(
        !binary(&path, "index")
            .arg("--no-embeddings")
            .output()
            .unwrap()
            .status
            .success()
    );
}

#[test]
fn blink_indexes_an_existing_store_and_tracks_new_revisions_by_default() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("private");
    assert!(binary(&path, "init").output().unwrap().status.success());
    let mut legacy = binary(&path, "mcp");
    legacy.arg("--no-embeddings");
    let mut first = Client::launch(legacy);
    let saved = first.tool(
        "remember",
        json!({
            "key":"fleet", "statement":"automobile", "origin":"policy",
            "source":"Reason: passenger safety", "quote":"passenger safety"
        }),
    );
    let query = json!({"query":"car"});
    assert_eq!(
        first.tool("contextualize", query.clone())["semantic"],
        "unavailable"
    );
    first.close();

    let mut c = Client::new(&path);
    let wait = |c: &mut Client, receipt: &Value| {
        let state = c.tool(
            "index_status",
            json!({"reference":receipt["reference"],"wait":true}),
        );
        assert_eq!(state["state"], "done");
    };
    wait(&mut c, &saved);
    let unrelated = c.tool(
        "remember",
        json!({
            "key":"food", "statement":"cabbage", "origin":"menu", "source":"vegetables"
        }),
    );
    wait(&mut c, &unrelated);
    assert_eq!(c.tool("search", query.clone())["hits"], json!([]));
    let result = c.tool("contextualize", query.clone());
    assert_eq!(result["semantic"], "ready");
    let decision = &result["matches"][0]["decision"];
    assert_eq!(decision["record"]["reference"], saved["reference"]);
    assert_eq!(
        c.tool(
            "inspect",
            json!({"citation":decision["reason"]["citation"]})
        )["text"],
        "passenger safety"
    );
    let revised = c.tool(
        "revise",
        json!({
            "expected":saved["reference"], "key":"fleet-2", "statement":"automobile",
            "origin":"new policy", "source":"No explanation."
        }),
    );
    wait(&mut c, &revised);
    c.close();
    let mut reopened = Client::new(&path);
    let latest = reopened.tool("contextualize", query);
    let decision = &latest["matches"][0]["decision"];
    assert_eq!(decision["record"]["reference"], revised["reference"]);
    assert_eq!(decision["reason"]["status"], "unknown");
    assert!(
        latest["matches"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["decision"]["record"]["reference"] != saved["reference"])
    );
    reopened.close();
}

#[test]
fn blink_drains_multiple_startup_batches_without_another_write() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("private");
    assert!(binary(&path, "init").output().unwrap().status.success());
    let mut cmd = binary(&path, "mcp");
    cmd.arg("--no-embeddings");
    let mut writer = Client::launch(cmd);
    let mut receipts = Vec::new();
    // More than both the first 32 entries and the first background batch.
    for n in 0..67 {
        let item = writer.tool(
            "remember",
            json!({
                "key":format!("job-{n}"), "statement":format!("automobile {n}"),
                "origin":"policy", "source":"fleet"
            }),
        );
        receipts.push(item["reference"].clone());
    }
    writer.close();
    let mut session = Client::new(&path);
    for reference in receipts {
        let status = session.tool("index_status", json!({"reference":reference, "wait":true}));
        assert_eq!(status["state"], "done");
        assert_eq!(status["attempts"], 1);
    }
    let packet = session.tool("contextualize", json!({"query":"car"}));
    assert_eq!(packet["semantic"], "ready");
    assert!(!packet["matches"].as_array().unwrap().is_empty());
    session.close();
}

#[test]
fn model_enabled_session_indexes_both_the_startup_backlog_and_new_commits() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("private");
    assert!(binary(&path, "init").output().unwrap().status.success());
    let mut offline = binary(&path, "mcp");
    offline.arg("--no-embeddings");
    let mut first = Client::launch(offline);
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
    // A default startup must neither reuse nor replace a custom vector space.
    let mut other = Client::new(&path);
    let packet = other.tool("contextualize", json!({"query":"storage"}));
    assert_eq!(packet["semantic"], "unavailable");
    assert_eq!(
        packet["matches"][0]["decision"]["record"]["reference"],
        old["reference"]
    );
    other.close();
    let mut resume = binary(&path, "mcp");
    resume.arg("--embeddings").arg(&model);
    let mut c = Client::launch(resume);
    let packet = c.tool("contextualize", json!({"query":"persistence"}));
    assert_eq!(packet["semantic"], "ready");
    assert_eq!(
        packet["matches"][0]["decision"]["record"]["reference"],
        old["reference"]
    );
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
