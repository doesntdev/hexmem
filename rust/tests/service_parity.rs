use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    path::Path,
    process::{Child, Command, Stdio},
    time::Duration,
};
fn cmd(path: &Path, op: &str) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_hexmem"));
    c.arg("--root").arg(path).args(["--scope", "sample", op]);
    c
}
struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
impl Server {
    fn start(root: &Path) -> (Self, String, String) {
        let mut child = Self(
            cmd(root, "serve")
                .stdout(Stdio::piped())
                .stdin(Stdio::null())
                .spawn()
                .unwrap(),
        );
        let mut line = String::new();
        BufReader::new(child.0.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert!(!line.is_empty(), "expected service startup record");
        let info: Value = serde_json::from_str(&line).unwrap();
        let addr = info["address"].as_str().unwrap().to_string();
        assert!(addr.starts_with("127.0.0.1:"));
        let path = info["credential_file"].as_str().unwrap().to_string();
        assert!(Path::new(&path).starts_with(root));
        (child, addr, path)
    }
}
fn http(addr: &str, token: Option<&str>, name: &str, body: Value) -> (u16, Value) {
    let mut stream = TcpStream::connect(addr).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let data = body.to_string();
    let header = token
        .map(|s| format!("Authorization: Bearer {s}\r\n"))
        .unwrap_or_default();
    write!(stream,"POST /v3/tools/{name} HTTP/1.1\r\nHost: {addr}\r\n{header}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{data}",data.len()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (headers, text) = response.split_once("\r\n\r\n").unwrap();
    let code = headers.split_whitespace().nth(1).unwrap().parse().unwrap();
    assert!(headers.to_lowercase().contains("cache-control: no-store"));
    (code, serde_json::from_str(text).unwrap())
}
#[test]
fn overwriting_the_credential_file_even_at_equal_length_invalidates_the_session() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("private");
    assert!(cmd(&root, "init").output().unwrap().status.success());
    let (_server, addr, file) = Server::start(&root);
    let token = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, "!".repeat(token.len())).unwrap();
    assert_eq!(
        http(&addr, Some(&token), "search", json!({"query":"storage"})).0,
        401
    );
    std::fs::write(file, &token).unwrap();
    assert_eq!(
        http(&addr, Some(&token), "search", json!({"query":"storage"})).0,
        401
    );
}
#[test]
fn current_credential_only_and_the_same_evidence_after_restart() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path().join("private");
    assert!(cmd(&root, "init").output().unwrap().status.success());
    let (server, addr, file) = Server::start(&root);
    let token = std::fs::read_to_string(&file).unwrap();
    assert!(!cmd(&root, "init").output().unwrap().status.success());
    assert_eq!(
        http(&addr, None, "search", json!({"query":"storage"})).0,
        401
    );
    assert_eq!(
        http(&addr, Some("wrong"), "search", json!({"query":"storage"})).0,
        401
    );
    let (code, saved) = http(
        &addr,
        Some(&token),
        "remember",
        json!({"statement":"Use replaceable storage services","key":"choice","origin":"meeting","source":"Why? so we can swap or build our own.","quote":"so we can swap or build our own"}),
    );
    assert_eq!(code, 200);
    assert_eq!(
        http(
            &addr,
            Some(&token),
            "search",
            json!({"query":"storage","scope":"other"})
        )
        .0,
        422
    );
    assert_ne!(
        http(
            &addr,
            Some(&token),
            "capture-policy",
            json!({"enabled":true})
        )
        .0,
        200
    );
    std::fs::remove_file(file).unwrap();
    assert_eq!(
        http(&addr, Some(&token), "search", json!({"query":"storage"})).0,
        401
    );
    drop(server);
    let (_new, addr, file) = Server::start(&root);
    assert_eq!(
        http(&addr, Some(&token), "search", json!({"query":"storage"})).0,
        401
    );
    let token = std::fs::read_to_string(file).unwrap();
    let call = |name, args| {
        let (status, result) = http(&addr, Some(&token), name, args);
        assert_eq!(status, 200);
        result
    };
    let progress = call(
        "index_status",
        json!({"reference":saved["reference"],"wait":true}),
    );
    assert_eq!(progress["state"], "done");
    let packet = call("contextualize", json!({"query":"storage"}));
    assert_eq!(packet["semantic"], "ready");
    assert_eq!(
        packet["matches"][0]["decision"]["record"]["reference"],
        saved["reference"]
    );
    let found = call("search", json!({"query":"storage"}));
    assert_eq!(found["hits"][0], saved["reference"]);
    let result = call("explain", json!({"reference":found["hits"][0]}));
    let quote = call("inspect", json!({"citation":result["reason"]["citation"]}));
    assert_eq!(quote["text"], "so we can swap or build our own");
}
