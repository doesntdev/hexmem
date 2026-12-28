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
