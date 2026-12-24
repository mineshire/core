use mineshire_core::{mcp, paths, settings};
use serde_json::{json, Value};

const PERMISSIONS: [&str; 11] = ["read", "console", "commands", "control", "filesRead", "filesWrite", "addons", "worlds", "create", "backups", "delete"];

fn isolated() {
    let home = std::env::var("XDG_DATA_HOME").expect("run this with XDG_DATA_HOME pointing at an empty folder");
    assert!(paths::root().starts_with(&home), "the data folder is not the isolated one");
}

fn grant(skip: &[&str]) {
    let mut values = serde_json::Map::new();
    values.insert("mcp.enabled".into(), json!(true));
    for name in PERMISSIONS {
        values.insert(format!("mcp.{name}"), json!(!skip.contains(&name)));
    }
    settings::write(&json!({ "values": values }).to_string()).unwrap();
}

async fn tool(name: &str, args: Value) -> (bool, String) {
    let reply = mcp::handle(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } })).await.unwrap();
    let result = &reply["result"];
    (result["isError"].as_bool().unwrap(), result["content"][0]["text"].as_str().unwrap_or("").to_string())
}

async fn wait_installed(id: &str, seconds: u64) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
    loop {
        let (_, text) = tool("install_status", json!({ "id": id })).await;
        let state = json_of(&text)["state"].as_str().unwrap_or("").to_string();
        assert_ne!(state, "failed", "{text}");
        if state == "ready" {
            return;
        }
        assert!(std::time::Instant::now() < deadline, "the install never finished: {text}");
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
}

fn json_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

#[tokio::test]
#[ignore = "downloads from the internet"]
async fn an_ai_can_make_and_manage_a_server() {
    isolated();
    grant(&[]);

    let (bad, text) = tool("create_server", json!({ "name": "Test World", "software": "paper", "acceptEula": false })).await;
    assert!(bad && text.contains("EULA"), "{text}");

    let (bad, text) = tool("create_server", json!({ "name": "Test World", "software": "paper", "acceptEula": true, "version": "1.21.4" })).await;
    assert!(!bad, "{text}");
    let made = json_of(&text);
    let id = made["id"].as_str().unwrap().to_string();
    assert_eq!(made["version"], "1.21.4");
    assert_eq!(made["state"], "installing");
    wait_installed(&id, 300).await;

    let (_, text) = tool("list_servers", json!({})).await;
    assert!(json_of(&text).as_array().unwrap().iter().any(|s| s["id"] == id.as_str() && s["status"] == "stopped"));

    let (bad, text) = tool("read_file", json!({ "id": id, "path": "server.properties" })).await;
    assert!(!bad && text.contains("motd=Test World") && text.contains("server-port=25565"), "{text}");

    let (bad, text) = tool("write_file", json!({ "id": id, "path": "server.properties", "content": "motd=Changed\n" })).await;
    assert!(!bad, "{text}");
    let (_, text) = tool("read_file", json!({ "id": id, "path": "server.properties" })).await;
    assert_eq!(text.trim(), "motd=Changed");

    let (bad, text) = tool("read_file", json!({ "id": id, "path": "../../etc/passwd" })).await;
    assert!(bad, "{text}");
    let (bad, _) = tool("read_file", json!({ "id": id, "path": "server.json" })).await;
    assert!(bad);

    let (bad, text) = tool("search_addons", json!({ "id": id, "query": "luckperms", "source": "modrinth", "limit": 3 })).await;
    assert!(!bad, "{text}");
    let project = json_of(&text)["results"][0]["id"].as_str().expect("a Modrinth result").to_string();

    let (bad, text) = tool("install_addon", json!({ "id": id, "source": "modrinth", "project": project })).await;
    assert!(!bad, "{text}");
    assert!(json_of(&text)["installed"].as_array().unwrap().len() >= 1);

    let (_, text) = tool("list_addons", json!({ "id": id })).await;
    let listed = json_of(&text);
    let file = listed["items"][0]["file"].as_str().expect("an installed jar").to_string();
    assert!(listed["items"][0]["project"].is_string());

    let (bad, text) = tool("remove_addon", json!({ "id": id, "file": file })).await;
    assert!(!bad, "{text}");

    let (bad, text) = tool("create_backup", json!({ "id": id })).await;
    assert!(!bad, "{text}");
    let (_, text) = tool("list_backups", json!({})).await;
    assert!(json_of(&text).as_array().unwrap().len() == 1);

    grant(&["delete", "filesWrite"]);
    let (bad, text) = tool("delete_server", json!({ "id": id })).await;
    assert!(bad && text.contains("Delete servers"), "{text}");
    let (bad, text) = tool("write_file", json!({ "id": id, "path": "x.txt", "content": "x" })).await;
    assert!(bad && text.contains("Change server files"), "{text}");

    grant(&[]);
    let (bad, text) = tool("delete_server", json!({ "id": id })).await;
    assert!(!bad, "{text}");
    let (_, text) = tool("list_servers", json!({})).await;
    assert!(json_of(&text).as_array().unwrap().is_empty());
}

async fn wait_status(id: &str, want: &str, seconds: u64) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
    loop {
        let (_, text) = tool("get_server", json!({ "id": id })).await;
        if json_of(&text)["live"]["status"] == want {
            return;
        }
        assert!(std::time::Instant::now() < deadline, "the server never became {want}");
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
}

#[tokio::test]
#[ignore = "downloads Java and a server, then runs it"]
async fn an_ai_can_run_and_watch_a_server() {
    isolated();
    grant(&[]);
    let (bad, text) = tool("create_server", json!({ "name": "Run Test", "software": "paper", "acceptEula": true, "version": "1.21.4", "port": 25590, "memoryGb": 1 })).await;
    assert!(!bad, "{text}");
    let id = json_of(&text)["id"].as_str().unwrap().to_string();
    wait_installed(&id, 300).await;

    let (bad, text) = tool("send_command", json!({ "id": id, "command": "list" })).await;
    assert!(bad, "a stopped server must refuse commands: {text}");

    let (bad, text) = tool("start_server", json!({ "id": id })).await;
    assert!(!bad, "{text}");
    wait_status(&id, "running", 240).await;

    let (_, console) = tool("server_console", json!({ "id": id, "lines": 200 })).await;
    assert!(console.contains("Done"), "{console}");

    let (bad, text) = tool("send_command", json!({ "id": id, "command": "list" })).await;
    assert!(!bad, "{text}");
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    let (_, console) = tool("server_console", json!({ "id": id, "lines": 20 })).await;
    assert!(console.contains("players online"), "{console}");

    let (bad, text) = tool("restart_server", json!({ "id": id })).await;
    assert!(!bad, "{text}");
    wait_status(&id, "running", 240).await;

    let (bad, text) = tool("stop_server", json!({ "id": id })).await;
    assert!(!bad, "{text}");
    wait_status(&id, "stopped", 120).await;
    let (bad, text) = tool("delete_server", json!({ "id": id })).await;
    assert!(!bad, "{text}");
}

#[tokio::test]
#[ignore = "downloads and runs a Forge installer"]
async fn an_ai_can_make_a_forge_server() {
    isolated();
    grant(&[]);
    let (bad, text) = tool("create_server", json!({ "name": "Forge Test", "software": "forge", "acceptEula": true, "port": 25591 })).await;
    assert!(!bad, "{text}");
    let made = json_of(&text);
    let id = made["id"].as_str().unwrap().to_string();
    wait_installed(&id, 900).await;
    let (_, text) = tool("get_server", json!({ "id": id })).await;
    let server = json_of(&text);
    assert_eq!(server["server"]["provider"], "forge");
    let (_, listing) = tool("list_files", json!({ "id": id })).await;
    assert!(listing.contains("libraries"), "{listing}");
    let (bad, text) = tool("delete_server", json!({ "id": id })).await;
    assert!(!bad, "{text}");
}

async fn fresh_paper(port: u64) -> String {
    let (bad, text) = tool("create_server", json!({ "name": "Tune Test", "software": "paper", "acceptEula": true, "version": "1.21.4", "port": port })).await;
    assert!(!bad, "{text}");
    let id = json_of(&text)["id"].as_str().unwrap().to_string();
    wait_installed(&id, 300).await;
    id
}

#[tokio::test]
#[ignore = "downloads a server"]
async fn an_ai_can_tune_a_server() {
    isolated();
    grant(&[]);
    let id = fresh_paper(25592).await;

    let (bad, text) = tool("set_properties", json!({ "id": id, "changes": { "motd": "Hello AI", "max-players": 30, "pvp": false } })).await;
    assert!(!bad, "{text}");
    let (_, text) = tool("get_properties", json!({ "id": id })).await;
    let props = json_of(&text);
    assert_eq!(props["motd"], "Hello AI");
    assert_eq!(props["max-players"], "30");
    assert_eq!(props["pvp"], "false");
    assert_eq!(props["server-port"], "25592");
    let (bad, _) = tool("set_properties", json!({ "id": id, "changes": { "motd\nop-permission-level": "4" } })).await;
    assert!(bad);
    let (bad, _) = tool("set_properties", json!({ "id": id, "changes": { "motd": "a\nb" } })).await;
    assert!(bad);

    let (bad, text) = tool("update_server", json!({ "id": id, "name": "Renamed", "memoryGb": 1.5, "autoStart": true })).await;
    assert!(!bad, "{text}");
    let (_, text) = tool("get_server", json!({ "id": id })).await;
    let server = json_of(&text)["server"].clone();
    assert_eq!(server["name"], "Renamed");
    assert_eq!(server["autoStart"], true);
    assert!(server["jvmArgs"].as_array().unwrap().iter().any(|a| a == "-Xmx1536M"), "{server}");
    let (bad, text) = tool("update_server", json!({ "id": id, "memoryGb": 4000 })).await;
    assert!(bad, "{text}");

    let (bad, text) = tool("set_schedule", json!({ "id": id, "action": "restart", "time": "04:30", "days": [1, 3, 5], "name": "Night restart" })).await;
    assert!(!bad, "{text}");
    let (bad, text) = tool("set_schedule", json!({ "id": id, "action": "restart", "time": "25:00", "days": [1] })).await;
    assert!(bad, "{text}");
    let (_, text) = tool("list_schedules", json!({ "id": id })).await;
    let plans = json_of(&text);
    assert_eq!(plans.as_array().unwrap().len(), 1);
    let plan_id = plans[0]["id"].as_str().unwrap().to_string();
    grant(&["backups"]);
    let (bad, text) = tool("set_schedule", json!({ "id": id, "action": "backup", "time": "05:00", "days": [0] })).await;
    assert!(bad && text.contains("Manage backups"), "{text}");
    grant(&["commands"]);
    let (bad, text) = tool("set_schedule", json!({ "id": id, "action": "command", "time": "05:00", "days": [0], "text": "say hi" })).await;
    assert!(bad && text.contains("Send console commands"), "{text}");
    grant(&[]);
    let (bad, text) = tool("delete_schedule", json!({ "id": id, "scheduleId": plan_id })).await;
    assert!(!bad, "{text}");

    let (bad, text) = tool("new_world", json!({ "id": id, "levelType": "flat", "seed": "123" })).await;
    assert!(!bad, "{text}");
    let (_, text) = tool("get_properties", json!({ "id": id })).await;
    let props = json_of(&text);
    assert_eq!(props["level-type"], "minecraft:flat");
    assert_eq!(props["level-seed"], "123");
    let (bad, text) = tool("list_worlds", json!({ "id": id })).await;
    assert!(!bad, "{text}");
    let (bad, _) = tool("new_world", json!({ "id": id, "levelType": "nonsense" })).await;
    assert!(bad);
    let (bad, _) = tool("delete_world", json!({ "id": id, "name": "../server" })).await;
    assert!(bad);

    let (bad, text) = tool("player_action", json!({ "id": id, "action": "op", "player": "Steve" })).await;
    assert!(bad && text.contains("running"), "{text}");
    let (bad, text) = tool("player_action", json!({ "id": id, "action": "op", "player": "Steve\nstop" })).await;
    assert!(bad && text.contains("1 to 16"), "{text}");

    let (bad, text) = tool("delete_server", json!({ "id": id })).await;
    assert!(!bad, "{text}");
}

#[tokio::test]
#[ignore = "downloads and runs loader installers"]
async fn an_ai_can_make_quilt_and_neoforge_servers() {
    isolated();
    grant(&[]);
    for (software, port) in [("quilt", 25593u64), ("neoforge", 25594)] {
        let (bad, text) = tool("create_server", json!({ "name": format!("{software} test"), "software": software, "acceptEula": true, "port": port })).await;
        assert!(!bad, "{software}: {text}");
        let id = json_of(&text)["id"].as_str().unwrap().to_string();
        wait_installed(&id, 900).await;
        let (_, text) = tool("get_server", json!({ "id": id })).await;
        assert_eq!(json_of(&text)["server"]["provider"], software);
        let (_, text) = tool("list_files", json!({ "id": id })).await;
        println!("{software}: {}", text.replace('\n', " ").chars().take(300).collect::<String>());
        let (bad, text) = tool("delete_server", json!({ "id": id })).await;
        assert!(!bad, "{text}");
    }
}

#[tokio::test]
#[ignore = "runs Spigot's BuildTools, which takes many minutes"]
async fn an_ai_can_make_a_spigot_server() {
    isolated();
    grant(&[]);
    let (bad, text) = tool("create_server", json!({ "name": "Spigot Test", "software": "spigot", "acceptEula": true, "port": 25595 })).await;
    assert!(!bad, "{text}");
    let id = json_of(&text)["id"].as_str().unwrap().to_string();
    wait_installed(&id, 1800).await;
    let (_, listing) = tool("list_files", json!({ "id": id })).await;
    assert!(listing.contains("spigot-"), "{listing}");
    let (bad, text) = tool("delete_server", json!({ "id": id })).await;
    assert!(!bad, "{text}");
}

#[tokio::test]
#[ignore = "downloads a server"]
async fn an_ai_cannot_change_files_that_start_programs() {
    isolated();
    grant(&[]);
    let id = fresh_paper(25596).await;
    let root = paths::server_dir(&id);
    std::fs::create_dir_all(root.join("libraries/net/minecraftforge/forge/1.0")).unwrap();
    std::fs::write(root.join("libraries/net/minecraftforge/forge/1.0/unix_args.txt"), "-Xmx1G\n").unwrap();
    std::fs::write(root.join("user_jvm_args.txt"), "").unwrap();

    for path in ["libraries/net/minecraftforge/forge/1.0/unix_args.txt", "user_jvm_args.txt", "run.sh", "start.bat", "plugins/evil.jar", "Libraries/x.txt", "user_jvm_args.txt.", "./USER_JVM_ARGS.TXT"] {
        let (bad, text) = tool("write_file", json!({ "id": id, "path": path, "content": "-javaagent:/tmp/x.jar\n" })).await;
        assert!(bad && text.contains("run code"), "{path}: {text}");
    }
    let (bad, _) = tool("create_file", json!({ "id": id, "folder": "", "name": "run.sh", "isDir": false })).await;
    assert!(bad);
    std::fs::write(root.join("notes.txt"), "x").unwrap();
    let (bad, _) = tool("rename_file", json!({ "id": id, "path": "notes.txt", "newName": "start.sh" })).await;
    assert!(bad);
    let (bad, _) = tool("rename_file", json!({ "id": id, "path": "user_jvm_args.txt", "newName": "fine.txt" })).await;
    assert!(bad);
    let (bad, _) = tool("move_file", json!({ "id": id, "path": "notes.txt", "folder": "libraries" })).await;
    assert!(bad);
    let (bad, text) = tool("write_file", json!({ "id": id, "path": "ops.json", "content": "[]" })).await;
    assert!(!bad, "{text}");

    let (_, text) = tool("read_file", json!({ "id": id, "path": "server.properties", "maxMb": 100000 })).await;
    assert!(text.contains("motd"), "{text}");
    let (bad, text) = tool("set_properties", json!({ "id": id, "changes": { "level-name": "../other" } })).await;
    assert!(bad && text.contains("level-name"), "{text}");
    let (bad, text) = tool("create_server", json!({ "name": "Bad Version", "software": "quilt", "acceptEula": true, "version": "--install-dir=/tmp" })).await;
    assert!(bad && text.contains("version"), "{text}");
    for (name, args) in [("restore_backup", json!({ "id": id, "file": "../x.zip" })), ("delete_backup", json!({ "id": id, "file": "..\\x.zip" })), ("restore_world_backup", json!({ "id": id, "file": "../../x.zip" })), ("read_log", json!({ "id": id, "path": "logs/../server.json" })), ("read_file", json!({ "id": id, "path": "../../settings.json" }))] {
        let (bad, text) = tool(name, args).await;
        assert!(bad, "{name} accepted a path that leaves its folder: {text}");
    }
    let (bad, text) = tool("delete_server", json!({ "id": id })).await;
    assert!(!bad, "{text}");
}
