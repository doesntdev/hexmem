//! Local MCP tools transport. One request at a time; no HTTP listener or sampling.
use crate::tools::{Session, catalog};
use hexmem::{Error, Result};
use serde_json::{Value, json};
use std::io::{self, Write};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};

pub const MAX_FRAME: u64 = 20 * 1024 * 1024;
// Pre-Blink development binaries share our package version but cannot index.
// Do not let a freshly updated client silently route to one of those owners.
pub(crate) const OWNER_VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "/blink-1");
const VERSION: &str = "2025-06-18";
const MODERN: &str = "2026-07-28";
const PROTOCOL: &str = "io.modelcontextprotocol/protocolVersion";
const CAPABILITIES: &str = "io.modelcontextprotocol/clientCapabilities";
const CLIENT: &str = "io.modelcontextprotocol/clientInfo";
const SERVER: &str = "io.modelcontextprotocol/serverInfo";

fn server_info() -> Value {
    json!({"name":"hexmem","version":env!("CARGO_PKG_VERSION")})
}

/// Modern requests each stand on their own. Client metadata is not an identity
/// authority, nor does a successful discovery upgrade the rest of a stream.
fn modern(
    id: &Value,
    method: &str,
    params: &Value,
    phase: &Phase,
) -> std::result::Result<bool, Value> {
    let meta = &params["_meta"];
    let attempted = [PROTOCOL, CAPABILITIES, CLIENT]
        .iter()
        .any(|key| meta.get(*key).is_some());
    if !attempted
        && method != "server/discover"
        && (method == "initialize" || method == "ping" || *phase != Phase::New)
    {
        if params.get("_meta").is_some() && !meta.is_object() {
            return Err(failure(id, -32602, "Invalid request metadata"));
        }
        return Ok(false);
    }
    let Some(version) = meta[PROTOCOL].as_str() else {
        return Err(failure(id, -32602, "Missing protocol version"));
    };
    if version != MODERN {
        let mut error = failure(id, -32022, "Unsupported protocol version");
        error["error"]["data"] = json!({"supported":[MODERN,VERSION],"requested":version});
        return Err(error);
    }
    if !meta[CAPABILITIES].is_object()
        || meta
            .get(CLIENT)
            .is_some_and(|v| !v["name"].is_string() || !v["version"].is_string())
    {
        return Err(failure(id, -32602, "Invalid client metadata"));
    }
    Ok(true)
}
#[derive(PartialEq)]
enum Phase {
    New,
    Negotiating,
    Ready,
}
fn failure(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}
/// Keep protocol state per stdio stream. Only tool calls can be delegated to a profile owner.
pub(crate) trait Endpoint {
    fn tools(&self) -> Value {
        catalog()
    }
    fn instructions(&self) -> Option<&'static str> {
        None
    }
    async fn invoke(&self, name: &str, args: Value) -> Value;
}
pub(crate) fn outcome(result: Result<Value>) -> Value {
    match result {
        Ok(data) => json!({"isError":false,"content":[{"type":"text","text":data.to_string()}]}),
        Err(e) => json!({"isError":true,"content":[{"type":"text","text":e.to_string()}]}),
    }
}
impl Endpoint for Session {
    async fn invoke(&self, name: &str, args: Value) -> Value {
        outcome(self.call(name, args).await)
    }
}
async fn handle(session: &impl Endpoint, phase: &mut Phase, v: Value) -> Option<Value> {
    if v["jsonrpc"] != "2.0" || !v["method"].is_string() {
        return Some(failure(&Value::Null, -32600, "Invalid Request"));
    }
    let method = v["method"].as_str()?;
    // Never dispatch a mutating request sent as an unacknowledged notification.
    let Some(id) = v.get("id") else {
        if method == "notifications/initialized" && *phase == Phase::Negotiating {
            *phase = Phase::Ready;
        }
        return None;
    };
    if !(id.is_string() || id.is_i64() || id.is_u64()) {
        return Some(failure(&Value::Null, -32600, "Invalid request id"));
    }
    let params = &v["params"];
    let modern = match modern(id, method, params, phase) {
        Ok(b) => b,
        Err(e) => return Some(e),
    };
    let mut result = match method {
        "server/discover" if modern => {
            let mut reply =
                json!({"supportedVersions":[MODERN,VERSION],"capabilities":{"tools":{}}});
            if let Some(text) = session.instructions() {
                reply["instructions"] = json!(text);
            }
            reply
        }
        "ping" => json!({}),
        "initialize" if !modern && *phase == Phase::New => {
            if !params["protocolVersion"].is_string()
                || !params["capabilities"].is_object()
                || !params["clientInfo"].is_object()
            {
                return Some(failure(id, -32602, "Invalid initialize parameters"));
            }
            *phase = Phase::Negotiating;
            let mut reply = json!({"protocolVersion":VERSION,"capabilities":{"tools":{"listChanged":false}},"serverInfo":server_info()});
            if let Some(text) = session.instructions() {
                reply["instructions"] = json!(text);
            }
            reply
        }
        _ if !modern && *phase != Phase::Ready => {
            return Some(failure(id, -32600, "Initialize the session first"));
        }
        "tools/list" => session.tools(),
        "tools/call" => {
            let Some(name) = params["name"].as_str() else {
                return Some(failure(id, -32602, "Missing tool name"));
            };
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            session.invoke(name, args).await
        }
        _ => return Some(failure(id, -32601, "Method not found")),
    };
    if modern {
        result["resultType"] = json!("complete");
        result["_meta"][SERVER] = server_info();
        if matches!(method, "server/discover" | "tools/list") {
            // These catalogs depend on the binding and its current grants.
            result["cacheScope"] = json!("private");
            result["ttlMs"] = json!(0);
        }
    }
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}

pub async fn serve(session: &impl Endpoint) -> Result<()> {
    let mut phase = Phase::New;
    let mut input = BufReader::new(tokio::io::stdin());
    let mut frame = Vec::new();
    loop {
        frame.clear();
        if (&mut input)
            .take(MAX_FRAME + 1)
            .read_until(b'\n', &mut frame)
            .await?
            == 0
        {
            return Ok(());
        }
        if frame.len() as u64 > MAX_FRAME {
            return Err(Error::Invalid("request too large"));
        }
        let response = match serde_json::from_slice(&frame) {
            Ok(value) => handle(session, &mut phase, value).await,
            Err(_) => Some(failure(&Value::Null, -32700, "Parse error")),
        };
        if let Some(message) = response {
            let mut out = io::stdout().lock();
            writeln!(out, "{message}")?;
            out.flush()?;
        }
    }
}
