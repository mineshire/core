use std::collections::HashSet;

use serde_json::json;

use super::permissions::{Permission, ALL};
use super::{handle, tools};

#[test]
fn every_tool_name_is_unique() {
    let names: Vec<_> = tools().iter().map(|t| t.name).collect();
    let unique: HashSet<_> = names.iter().collect();
    assert_eq!(names.len(), unique.len());
}

#[test]
fn every_forwarded_tool_names_a_command_the_core_answers() {
    for tool in tools() {
        if let Some(command) = tool.api {
            assert!(crate::api::supported().contains(&command), "{} forwards to {command}", tool.name);
        }
    }
}

#[test]
fn every_permission_unlocks_at_least_one_tool() {
    for permission in ALL {
        assert!(tools().iter().any(|t| t.permission == permission), "{permission:?} unlocks nothing");
    }
}

#[test]
fn permission_ids_are_distinct_and_namespaced() {
    let ids: HashSet<_> = ALL.iter().map(|p| p.setting()).collect();
    assert_eq!(ids.len(), ALL.len());
    assert!(ids.iter().all(|id| id.starts_with("mcp.")));
    assert!(!ids.contains("mcp.enabled"));
    assert_eq!(Permission::Delete.setting(), "mcp.delete");
}

#[test]
fn every_tool_describes_an_object_schema() {
    for tool in tools() {
        let described = tool.describe();
        assert_eq!(described["inputSchema"]["type"], "object", "{}", tool.name);
        assert!(!tool.description.is_empty());
    }
}

#[test]
fn initialize_echoes_a_known_protocol_version() {
    let reply = crate::rt::block_on(handle(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-03-26" } }))).unwrap();
    assert_eq!(reply["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(reply["result"]["serverInfo"]["name"], "mineshire");
}

#[test]
fn an_unknown_protocol_version_gets_the_latest() {
    let reply = crate::rt::block_on(handle(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "1999-01-01" } }))).unwrap();
    assert_eq!(reply["result"]["protocolVersion"], "2025-06-18");
}

#[test]
fn notifications_get_no_answer() {
    assert!(crate::rt::block_on(handle(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))).is_none());
}

#[test]
fn an_unknown_method_is_an_error_not_a_crash() {
    let reply = crate::rt::block_on(handle(json!({ "jsonrpc": "2.0", "id": 7, "method": "resources/list" }))).unwrap();
    assert_eq!(reply["error"]["code"], -32601);
}

#[test]
fn the_tool_list_is_served_with_every_tool() {
    let reply = crate::rt::block_on(handle(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))).unwrap();
    assert_eq!(reply["result"]["tools"].as_array().unwrap().len(), tools().len());
}
