#[path = "support/binding.rs"]
mod support;
use serde_json::json;
use support::*;
#[tokio::test]
async fn two_sessions_one_commit() {
    let d = home();
    let h = d.path();
    let id = fixture_binding(h, true).await;
    let other = fixture_binding(h, false).await;
    let mut owner = client(h, &id);
    let mut second = client(h, &id);
    let record = owner.tool("remember", intent())["reference"].clone();
    let wait = json!({"reference":record,"wait":true});
    assert_eq!(second.tool("index_status", wait)["state"], "done");
    let similar = json!({"query":"CSV export"});
    let current = second.tool("contextualize", similar.clone());
    assert_eq!(current["semantic"], "ready");
    assert_eq!(
        current["matches"][0]["decision"]["record"]["reference"],
        record
    );
    let isolated = client(h, &other).tool("contextualize", similar);
    assert_eq!(isolated["matches"], json!([]));
    let cursor =
        owner.tool("context", json!({"reference":record,"depth":"explain"}))["cursor"].clone();
    assert!(cursor.is_string());
    assert_eq!(
        second.call("expand", json!({"cursor":cursor,"depth":"inspect"}))["isError"],
        true
    );
    let query = json!({"query":"CSV export"});
    assert_eq!(second.tool("search", query.clone())["hits"][0], record);
    assert_eq!(
        client(h, &other).tool("search", query.clone())["hits"],
        json!([])
    );
    let mut edit = intent();
    edit["expected"] = record.clone();
    edit["key"] = json!("correction");
    edit["statement"] = json!("CSV export stays");
    // Deliberately leave the write response unread; independently observe its durable effect.
    owner.send(json!({"jsonrpc":"2.0","id":90,"method":"tools/call","params":{"name":"revise","arguments":edit}}));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let confirmed = loop {
        let seen = second.tool("search", query.clone());
        if seen["hits"][0]["revision"] == 2 {
            break seen;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "committed edit not visible"
        );
        std::thread::yield_now();
    };
    assert_eq!(confirmed["hits"][0]["revision"], 2);
    drop(owner);
    let now = &confirmed["hits"][0];
    let state = second.tool("index_status", json!({"reference":now,"wait":true}));
    assert_eq!(state["state"], "done");
    assert_eq!(
        second.tool("contextualize", query.clone())["semantic"],
        "ready"
    );
    assert_eq!(
        second.tool("search", query.clone())["hits"],
        confirmed["hits"]
    );
    assert_eq!(
        second.call("expand", json!({"cursor":cursor,"depth":"inspect"}))["isError"],
        true
    );
    drop(second);
    assert_eq!(
        client(h, &id).tool("search", query)["hits"],
        confirmed["hits"]
    );
}

#[tokio::test]
async fn an_older_owner_cannot_silently_disable_the_bundled_model() {
    let d = home();
    let h = d.path();
    let id = fixture_binding(h, false).await;
    let owner = client(h, &id);
    let address = data(h).join("stores").join(&id).join("client-owner.json");
    let mut info: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&address).unwrap()).unwrap();
    // A pre-Blink owner identified itself using only the Cargo package version.
    info["version"] = json!(env!("CARGO_PKG_VERSION"));
    std::fs::write(&address, info.to_string()).unwrap();
    let old = command(h)
        .args(["connect", "--binding", &id])
        .output()
        .unwrap();
    assert!(!old.status.success());
    assert!(String::from_utf8_lossy(&old.stderr).contains("close other sessions"));
    drop(owner);
    let view = client(h, &id).tool("contextualize", json!({"query":"car"}));
    assert_eq!(view["semantic"], "ready");
}

#[tokio::test]
async fn simultaneous_clients_can_attach() {
    let d = home();
    let id = fixture_binding(d.path(), true).await;
    let barrier = std::sync::Barrier::new(3);
    std::thread::scope(|scope| {
        let start = || {
            barrier.wait();
            client(d.path(), &id)
        };
        let a = scope.spawn(start);
        let b = scope.spawn(start);
        barrier.wait();
        let (mut a, mut b) = (a.join().unwrap(), b.join().unwrap());
        let r = a.tool("remember", intent());
        assert_eq!(b.tool("remember", intent())["reference"], r["reference"]);
    });
}

#[cfg(windows)]
#[tokio::test]
async fn local_account_only() {
    let d = home();
    let h = d.path();
    let id = fixture_binding(h, true).await;
    let mut one = client(h, &id);
    let mut two = client(h, &id);
    assert_eq!(one.tool("remember", intent())["reference"]["revision"], 1);
    assert_eq!(
        two.tool("search", json!({"query":"CSV"}))["hits"][0]["revision"],
        1
    );
    let address = data(h).join("stores").join(&id).join("client-owner.json");
    let mut info: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&address).unwrap()).unwrap();
    info["name"] = json!(r"\\other\pipe\not-local");
    std::fs::write(address, info.to_string()).unwrap();
    assert!(
        !command(h)
            .args(["connect", "--binding", &id])
            .output()
            .unwrap()
            .status
            .success()
    );
    let open = home();
    std::fs::create_dir_all(data(open.path())).unwrap();
    support::restrict(open.path(), true);
    let (code, _) = dialog(open.path(), "setup", &["@Install CLI only", "apply"]);
    assert_ne!(code, 0);
    assert!(!data(open.path()).join("stores").exists());
}
