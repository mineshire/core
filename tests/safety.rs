use mineshire_core::files::launch;
use mineshire_core::{download, files, meta, paths, propfile};
use serde_json::json;
use std::fs;
use std::io::Write;
use std::path::PathBuf;

struct Gone(PathBuf);

impl Drop for Gone {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn server(id: &str, recorded: &str) -> Gone {
    let dir = paths::server_dir(id);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let record = json!({
        "id": recorded, "name": "x", "provider": "paper", "providerName": "Paper", "edition": "java", "version": "1",
        "createdAt": 0, "port": 25565, "maxPlayers": 1, "memoryGb": 1.0, "jvmArgs": [],
        "launch": { "kind": "java", "args": [] }, "javaMajor": 21, "restartOnCrash": false
    });
    fs::write(dir.join("server.json"), record.to_string()).unwrap();
    Gone(dir)
}

fn temp(name: &str) -> Gone {
    let dir = std::env::temp_dir().join(format!("mineshire-safety-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    Gone(dir)
}

#[test]
fn a_record_can_not_claim_to_be_another_server() {
    let _server = server("zz-safety-id", "../../elsewhere");
    assert_eq!(meta::read("zz-safety-id").unwrap().id, "zz-safety-id");
}

#[cfg(unix)]
#[test]
fn saving_a_file_never_writes_through_a_link() {
    let server = server("zz-safety-link", "zz-safety-link");
    let outside = temp("link");
    let target = outside.0.join("mine.txt");
    fs::write(&target, "secret=1\n").unwrap();
    for name in ["server.json.part", "server.properties"] {
        std::os::unix::fs::symlink(&target, server.0.join(name)).unwrap();
    }
    meta::write(&meta::read("zz-safety-link").unwrap()).unwrap();
    assert!(propfile::set(&server.0.join("server.properties"), &[("motd", "x")]).is_err());
    assert_eq!(fs::read_to_string(target).unwrap(), "secret=1\n");
}

#[cfg(unix)]
#[test]
fn saving_a_file_keeps_who_may_read_it() {
    use std::os::unix::fs::PermissionsExt;
    let folder = temp("mode");
    let file = folder.0.join("server.properties");
    fs::write(&file, "motd=a\n").unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
    propfile::set(&file, &[("motd", "b")]).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "motd=b\n");
    assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(fs::read_dir(&folder.0).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn links_and_pipes_a_plugin_left_are_not_followed() {
    use mineshire_core::{ops, transfer, worlds};
    let server = server("zz-safety-reads", "zz-safety-reads");
    let outside = temp("reads");
    fs::write(outside.0.join("secret"), "token").unwrap();
    fs::create_dir_all(outside.0.join("world")).unwrap();
    fs::write(outside.0.join("world").join("level.dat"), "keep").unwrap();
    std::os::unix::fs::symlink(outside.0.join("secret"), server.0.join("server-icon.png")).unwrap();
    std::os::unix::fs::symlink(outside.0.join("world"), server.0.join("world")).unwrap();
    assert!(std::process::Command::new("mkfifo").arg(server.0.join("pipe")).status().unwrap().success());

    assert_eq!(ops::icon("zz-safety-reads"), None);
    assert!(worlds::configure_new("zz-safety-reads", "normal", "", false).is_err());
    assert_eq!(fs::read_to_string(outside.0.join("world").join("level.dat")).unwrap(), "keep");

    let sent = transfer::pack(&[server.0.to_string_lossy().into_owned()]).unwrap();
    let packed = zip::ZipArchive::new(fs::File::open(transfer::outgoing(&sent.token).unwrap()).unwrap()).unwrap();
    assert!(packed.file_names().any(|name| name.ends_with("/server.json")));
    assert!(!packed.file_names().any(|name| name.contains("pipe") || name.contains("icon") || name.contains("level.dat")));
    transfer::discard(&sent.token).unwrap();
}

#[test]
fn settings_that_are_not_utf8_are_kept() {
    let folder = temp("latin");
    let file = folder.0.join("server.properties");
    fs::write(&file, b"motd=caf\xe9\nmax-players=5\n").unwrap();
    propfile::set(&file, &[("max-players", "9")]).unwrap();
    let text = fs::read_to_string(&file).unwrap();
    assert!(text.contains("motd=caf") && text.contains("max-players=9"), "{text}");
}

#[test]
fn a_zip_that_lies_about_its_size_is_stopped() {
    let folder = temp("zip");
    let file = folder.0.join("a.zip");
    let mut zip = zip::ZipWriter::new(fs::File::create(&file).unwrap());
    zip.start_file("big.bin", zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)).unwrap();
    zip.write_all(&vec![0u8; 5_000_000]).unwrap();
    zip.finish().unwrap();
    let mut bytes = fs::read(&file).unwrap();
    let real = 5_000_000u32.to_le_bytes();
    let spots: Vec<usize> = (0..bytes.len() - 4).filter(|at| bytes[*at..*at + 4] == real).collect();
    for at in spots {
        bytes[at..at + 4].copy_from_slice(&10u32.to_le_bytes());
    }
    fs::write(&file, bytes).unwrap();
    assert!(download::unpack(&file, &folder.0.join("out")).is_err());
    assert!(fs::metadata(folder.0.join("out").join("big.bin")).unwrap().len() <= 11);
}

#[test]
fn a_file_can_not_be_renamed_into_one_of_mineshires_own() {
    let server = server("zz-safety-own", "zz-safety-own");
    fs::write(server.0.join("a.txt"), "{}").unwrap();
    assert!(files::rename("zz-safety-own", "a.txt", "mineshire-addons.json").is_err());
    assert!(files::rename("zz-safety-own", "a.txt", "b.txt").is_ok());
}

#[test]
fn an_imported_folder_is_checked_all_the_way_down() {
    let folder = temp("import");
    let config = folder.0.join("config");
    fs::create_dir_all(config.join("deep")).unwrap();
    fs::write(config.join("a.yml"), "a: 1\n").unwrap();
    assert!(launch::check_import("", &config).is_ok());
    fs::write(config.join("paper-global.yml"), "watchdog:\n  restart-script: a.yml\n").unwrap();
    assert!(launch::check_import("", &config).is_err());
    fs::remove_file(config.join("paper-global.yml")).unwrap();
    fs::write(config.join("deep").join("run.sh"), "").unwrap();
    assert!(launch::check_import("", &config).is_err());
    assert!(launch::check_import("plugins", &config).is_ok());
}
