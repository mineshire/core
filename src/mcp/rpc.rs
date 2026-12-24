use serde_json::{json, Value};

use super::{permissions, run, tools};

const LATEST: &str = "2025-06-18";
const KNOWN: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

pub async fn handle(message: Value) -> Option<Value> {
    let id = message.get("id").cloned();
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let id = match id {
        Some(id) if !id.is_null() => id,
        _ => return None,
    };
    let outcome = match method {
        "initialize" => Ok(initialize(&params)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools().iter().map(|t| t.describe()).collect::<Vec<_>>() })),
        "tools/call" => Ok(call(&params).await),
        _ => Err((-32601, format!("This server doesn’t know “{method}”."))),
    };
    Some(match outcome {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, text)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": text } }),
    })
}

fn initialize(params: &Value) -> Value {
    let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("");
    let version = if KNOWN.contains(&asked) { asked } else { LATEST };
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": { "name": "mineshire", "version": env!("CARGO_PKG_VERSION") },
        "instructions": "Mineshire runs Minecraft servers on this computer. Call list_servers first to get server ids. Every tool needs its own permission, which the owner switches on in Mineshire under Settings, AI access; a tool that is switched off says so.",
    })
}

async fn call(params: &Value) -> Value {
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    let args = params.get("arguments").cloned().filter(|a| a.is_object()).unwrap_or_else(|| json!({}));
    if !permissions::enabled() {
        return failure("AI access is switched off in Mineshire. Ask the owner to turn it on under Settings, AI access.");
    }
    match run(name, args).await {
        Ok(Value::String(text)) => success(text),
        Ok(value) => success(serde_json::to_string_pretty(&value).unwrap_or_default()),
        Err(text) => failure(&text),
    }
}

fn success(text: String) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": false })
}

fn failure(text: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": text }], "isError": true })
}
