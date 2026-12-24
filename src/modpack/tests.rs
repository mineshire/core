use super::*;
use std::io::Write;

fn zip_with(path: &Path, entries: &[(&str, &str)]) {
    let mut writer = zip::ZipWriter::new(fs::File::create(path).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    for (name, body) in entries {
        writer.start_file(*name, options).unwrap();
        writer.write_all(body.as_bytes()).unwrap();
    }
    writer.finish().unwrap();
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mineshire-test-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

const INDEX: &str = r#"{"formatVersion":1,"game":"minecraft","name":"Test Pack","dependencies":{"minecraft":"1.20.1","fabric-loader":"0.15.7"},
  "files":[
    {"path":"mods/a.jar","hashes":{"sha1":"abc"},"env":{"client":"required","server":"required"},"downloads":["https://cdn.modrinth.com/data/x/versions/y/a.jar"]},
    {"path":"mods/client.jar","hashes":{"sha1":"ccc"},"env":{"client":"required","server":"unsupported"},"downloads":["https://cdn.modrinth.com/data/x/versions/y/c.jar"]},
    {"path":"mods/b.jar","hashes":{"sha1":"def"},"downloads":["https://evil.example/b.jar","https://github.com/o/r/releases/download/1/b.jar"]}]}"#;

#[test]
fn reads_a_modrinth_pack_and_skips_client_only_mods() {
    let dir = temp("mr");
    let pack = dir.join("p.mrpack");
    zip_with(&pack, &[("modrinth.index.json", INDEX)]);
    let info = inspect(&pack).unwrap();
    assert_eq!((info.mc_version.as_str(), info.loader.as_str(), info.loader_version.as_deref()), ("1.20.1", "fabric", Some("0.15.7")));
    assert_eq!(info.files.len(), 2);
    assert_eq!(info.client_only, 1);
    assert!(info.files[1].url.starts_with("https://github.com/"));
    assert_eq!(info.client_files.len(), 3);
    assert!(info.client_files.iter().any(|f| f.path == "mods/client.jar"));
    assert_eq!(info.client_overrides, ["overrides", "client-overrides"]);
}

#[test]
fn reads_a_curseforge_pack() {
    let dir = temp("cf");
    let pack = dir.join("p.zip");
    let manifest = r#"{"name":"CF Pack","minecraft":{"version":"1.20.1","modLoaders":[{"id":"forge-47.2.0","primary":true}]},
      "files":[{"projectID":1,"fileID":2,"required":true},{"projectID":3,"fileID":4,"required":false}],"overrides":"overrides"}"#;
    zip_with(&pack, &[("manifest.json", manifest)]);
    let info = inspect(&pack).unwrap();
    assert_eq!((info.loader.as_str(), info.loader_version.as_deref()), ("forge", Some("47.2.0")));
    assert_eq!(info.curse_files.len(), 1);
    assert_eq!(info.curse_files[0].file_id, 2);
}

#[test]
fn overrides_are_copied_and_cannot_escape() {
    let dir = temp("ov");
    let pack = dir.join("p.zip");
    zip_with(&pack, &[("overrides/config/a.toml", "a"), ("server-overrides/config/a.toml", "b"), ("overrides/../evil.txt", "x")]);
    let server = dir.join("server");
    fs::create_dir_all(&server).unwrap();
    assert!(extract_overrides(&pack, &server, &["overrides".into(), "server-overrides".into()]).is_err());
    assert!(!dir.join("evil.txt").exists());

    let pack = dir.join("q.zip");
    zip_with(&pack, &[("overrides/config/a.toml", "a"), ("server-overrides/config/a.toml", "b"), ("other/x.txt", "x")]);
    let n = extract_overrides(&pack, &server, &["overrides".into(), "server-overrides".into()]).unwrap();
    assert_eq!(n, 2);
    assert_eq!(fs::read_to_string(server.join("config/a.toml")).unwrap(), "b");
    assert!(!server.join("x.txt").exists());
}

#[test]
fn only_trusted_hosts_are_allowed() {
    assert!(allowed_host("https://cdn.modrinth.com/a.jar"));
    assert!(allowed_host("https://edge.forgecdn.net/files/1/2/a.jar"));
    assert!(allowed_host("https://hangarcdn.papermc.io/plugins/A/B/versions/1/PAPER/b.jar"));
    assert!(!allowed_host("http://cdn.modrinth.com/a.jar"));
    assert!(!allowed_host("https://cdn.modrinth.com.evil.example/a.jar"));
    assert!(!allowed_host("https://evil.example/cdn.modrinth.com/a.jar"));
}

#[test]
fn real_pack_smoke() {
    let Ok(path) = std::env::var("MINESHIRE_TEST_PACK") else { return };
    let info = inspect(Path::new(&path)).unwrap();
    println!("{} | {} {} {:?} | {} files, {} curse files, {} client-only | overrides {:?}", info.name, info.mc_version, info.loader, info.loader_version, info.files.len(), info.curse_files.len(), info.client_only, info.overrides);
}

#[tokio::test]
async fn real_pack_install_smoke() {
    let Ok(path) = std::env::var("MINESHIRE_TEST_PACK") else { return };
    let info = inspect(Path::new(&path)).unwrap();
    let dir = temp("real");
    let files: Vec<FetchFile> = info.files.iter().take(4).cloned().collect();
    if !files.is_empty() {
        fetch_all(&dir, &files, None, |f| println!("progress {f:.2}")).await.unwrap();
        for f in &files {
            let size = fs::metadata(dir.join(&f.path)).unwrap().len();
            println!("fetched {} ({} bytes, sha1 checked: {})", f.path, size, f.sha1.is_some());
            assert!(size > 0);
        }
    }
    let n = extract_overrides(Path::new(&path), &dir, &info.overrides).unwrap();
    println!("overrides: {n} files");
    if let Some(first) = files.first() {
        let bad = FetchFile { sha1: Some("0".repeat(40)), path: "mods/bad.jar".into(), ..first.clone() };
        assert!(fetch_all(&dir, &[bad], None, |_| {}).await.is_err());
        assert!(!dir.join("mods/bad.jar").exists());
    }
}

#[test]
fn client_only_mods_are_dropped_after_fetch() {
    let dir = temp("sides");
    fs::create_dir_all(dir.join("mods")).unwrap();
    zip_with(&dir.join("mods/cit.jar"), &[("fabric.mod.json", r#"{"id":"citresewn","environment":"client"}"#)]);
    zip_with(&dir.join("mods/both.jar"), &[("fabric.mod.json", r#"{"id":"api","environment":"*"}"#)]);
    zip_with(&dir.join("mods/quilt.jar"), &[("quilt.mod.json", r#"{"minecraft":{"environment":"client"}}"#)]);
    zip_with(&dir.join("mods/forge.jar"), &[("META-INF/mods.toml", "modLoader=\"javafml\"")]);
    let files: Vec<FetchFile> = ["cit", "both", "quilt", "forge"]
        .iter()
        .map(|n| FetchFile { url: String::new(), path: format!("mods/{n}.jar"), sha1: None, sha256: None })
        .collect();
    assert_eq!(drop_client_only(&dir, &files), 2);
    assert!(!dir.join("mods/cit.jar").exists());
    assert!(!dir.join("mods/quilt.jar").exists());
    assert!(dir.join("mods/both.jar").exists());
    assert!(dir.join("mods/forge.jar").exists());
    let _ = fs::remove_dir_all(dir);
}
