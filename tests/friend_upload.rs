use mineshire_core::{api, paths, rt, transfer};
use serde_json::json;
use std::fs;

#[test]
fn a_file_sent_in_pieces_lands_in_the_server() {
    let id = "zz-friend-upload";
    let server = paths::server_dir(id);
    let _ = fs::remove_dir_all(&server);
    fs::create_dir_all(&server).unwrap();
    let from = std::env::temp_dir().join(format!("mineshire-friend-upload-{}", std::process::id()));
    fs::create_dir_all(&from).unwrap();
    let ask = |command: &str, args| rt::block_on(api::call(command, args));

    let send = |name: &str, text: &str| {
        fs::write(from.join(name), text).unwrap();
        let packed = transfer::pack(&[from.join(name).to_string_lossy().into_owned()]).unwrap();
        let mut offset = 0;
        while offset < packed.size {
            let piece = transfer::read(&packed.token, offset).unwrap();
            ask("upload_chunk", json!({ "id": id, "token": packed.token, "offset": offset, "data": piece.data })).unwrap();
            offset += piece.length;
        }
        ask("upload_finish", json!({ "id": id, "token": packed.token, "size": packed.size })).unwrap();
        let path = format!("upload:{}/{name}", packed.token);
        let result = ask("files_import", json!({ "id": id, "folder": "", "paths": [path], "guarded": true }));
        ask("upload_discard", json!({ "id": id, "token": packed.token })).unwrap();
        result
    };
    let fine = send("notes.yml", "a: 1\n");
    let refused = send("spigot.yml", "settings:\n  restart-script: notes.yml\n");
    let landed = fs::read_to_string(server.join("notes.yml"));
    let slipped = server.join("spigot.yml").exists();
    let _ = fs::remove_dir_all(server);
    let _ = fs::remove_dir_all(from);
    assert_eq!(fine, Ok(json!(1)));
    assert_eq!(landed.unwrap(), "a: 1\n");
    assert!(refused.is_err() && !slipped);
}
