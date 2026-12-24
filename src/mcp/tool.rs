use serde_json::{json, Map, Value};

use super::permissions::Permission;

pub struct Arg {
    pub name: &'static str,
    pub kind: &'static str,
    pub required: bool,
    pub help: &'static str,
}

pub const fn req(name: &'static str, kind: &'static str, help: &'static str) -> Arg {
    Arg { name, kind, required: true, help }
}

pub const fn opt(name: &'static str, kind: &'static str, help: &'static str) -> Arg {
    Arg { name, kind, required: false, help }
}

pub struct Tool {
    pub name: &'static str,
    pub description: &'static str,
    pub permission: Permission,
    pub args: &'static [Arg],
    pub api: Option<&'static str>,
}

pub const fn tool(name: &'static str, permission: Permission, description: &'static str, args: &'static [Arg]) -> Tool {
    Tool { name, description, permission, args, api: None }
}

pub const fn forward(name: &'static str, api: &'static str, permission: Permission, description: &'static str, args: &'static [Arg]) -> Tool {
    Tool { name, description, permission, args, api: Some(api) }
}

impl Tool {
    pub fn describe(&self) -> Value {
        let mut properties = Map::new();
        for arg in self.args {
            let schema = match arg.kind {
                "integers" => json!({ "type": "array", "items": { "type": "integer" }, "description": arg.help }),
                kind => json!({ "type": kind, "description": arg.help }),
            };
            properties.insert(arg.name.into(), schema);
        }
        let required: Vec<&str> = self.args.iter().filter(|a| a.required).map(|a| a.name).collect();
        json!({
            "name": self.name,
            "description": self.description,
            "inputSchema": { "type": "object", "properties": properties, "required": required },
        })
    }
}

pub fn text(args: &Value, key: &str) -> Result<String, String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(String::from)
        .ok_or_else(|| format!("The request is missing “{key}”."))
}

pub fn optional_text(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(Value::as_str).map(String::from)
}

pub fn number(args: &Value, key: &str) -> Option<u64> {
    args.get(key).and_then(Value::as_u64)
}

pub fn done(message: impl Into<String>) -> Result<Value, String> {
    Ok(json!({ "ok": true, "message": message.into() }))
}

pub const ID: Arg = req("id", "string", "The server’s id, as listed by list_servers.");
