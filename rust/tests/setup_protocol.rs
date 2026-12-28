//! Same permissions before or after legacy initialization; no implicit writes.
#[path = "support/binding.rs"]
mod support;
use serde_json::{Value, json};
use support::*;
fn request(method: &str, mut params: Value) -> Value {
    params["_meta"] = json!({"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}});
    json!({"jsonrpc":"2.0","method":method,"id":"abc","params":params})
}
#[tokio::test]
async fn same_access_both_dialects() {
    let d = home();
    let h = d.path();
    let id = fixture_binding(h, false).await;
    let modern = || {
        let mut c = command(h);
        c.args(["connect", "--binding", &id]);
        Wire::raw(c)
    };
    let mut a = modern();
    let list = a.ask(request("tools/list", json!({})));
    assert_eq!(list["result"]["resultType"], "complete");
    let mut b = modern();
    let discovery = b.ask(request("server/discover", json!({})));
    assert_eq!(discovery["result"]["supportedVersions"][0], "2026-07-28");
    assert_eq!(
        discovery["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
        "hexmem"
    );
    let mut legacy = client(h, &id);
    let legacy_list = legacy.rpc("tools/list", json!({}));
    // Modern clients require cache hints. Profiles can have different grants.
    for reply in [&discovery, &list] {
        assert_eq!(reply["result"]["cacheScope"], "private");
        assert_eq!(reply["result"]["ttlMs"], 0);
    }
    assert!(legacy_list.get("cacheScope").is_none());
    assert!(legacy_list.get("ttlMs").is_none());
    assert_eq!(legacy_list["tools"], list["result"]["tools"]);
    let search = request(
        "tools/call",
        json!({"name":"search","arguments":{"query":"scope"}}),
    );
    assert_eq!(
        a.ask(search.clone())["result"]["content"],
        legacy.call("search", json!({"query":"scope"}))["content"]
    );
    let write = request(
        "tools/call",
        json!({"name":"remember","arguments":intent()}),
    );
    assert_eq!(b.ask(write)["result"]["isError"], true);
    let id = fixture_binding(h, true).await;
    let mut c = client(h, &id);
    let mut old = request(
        "tools/call",
        json!({"name":"remember","arguments":intent()}),
    );
    old["params"]["_meta"]["io.modelcontextprotocol/protocolVersion"] = json!("1900-01-01");
    let refused = c.ask(old);
    assert_eq!(refused["error"]["code"], -32022);
    assert_eq!(refused["error"]["data"]["requested"], "1900-01-01");
    let mut malformed = request(
        "tools/call",
        json!({"name":"remember","arguments":intent()}),
    );
    malformed["params"]["_meta"]["io.modelcontextprotocol/clientCapabilities"] = Value::Null;
    assert_eq!(c.ask(malformed)["error"]["code"], -32602);
    let mut notification = request(
        "tools/call",
        json!({"name":"remember","arguments":intent()}),
    );
    notification.as_object_mut().unwrap().remove("id");
    c.send(notification);
    assert_eq!(c.tool("search", json!({"query":"CSV"}))["hits"], json!([]));
    assert_eq!(c.tool("remember", intent())["reference"]["revision"], 1);
}
