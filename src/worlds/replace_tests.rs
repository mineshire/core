use super::*;
use crate::importer::{self, WorldImport};
use std::io::Write;

fn server_with_marker(tag: &str) -> (String, PathBuf) {
    let id = format!("test-replace-{tag}-{}", std::process::id());
    let base = paths::server_dir(&id);
    let _ = fs::remove_dir_all(&base);
    let _ = fs::remove_dir_all(paths::backups_dir().join(&id));
    fs::create_dir_all(base.join("world")).unwrap();
    fs::write(base.join("world").join("level.dat"), b"old").unwrap();
    fs::write(base.join("world").join("marker.txt"), b"old world").unwrap();
    (id, base)
}

fn new_world(tag: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("mineshire-new-world-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("level.dat"), b"new").unwrap();
    fs::write(folder.join("new.txt"), b"new world").unwrap();
    folder
}

fn clean(id: &str, source: &Path) {
    let _ = fs::remove_dir_all(paths::server_dir(id));
    let _ = fs::remove_dir_all(paths::backups_dir().join(id));
    let _ = fs::remove_dir_all(source);
}

fn replacing(backup: bool) -> WorldImport {
    WorldImport { replace: true, keep_players: false, activate: false, backup }
}

#[test]
fn replace_with_backup_keeps_the_old_world_in_a_backup() {
    let (id, base) = server_with_marker("with");
    let source = new_world("with");
    let result = importer::world(&id, &source, &replacing(true));
    let mine: Vec<_> = list_backups().into_iter().filter(|b| b.server_id == id).collect();
    let archived = mine.first().map(|b| {
        let zip = zip::ZipArchive::new(fs::File::open(paths::backups_dir().join(&id).join("worlds").join(&b.file)).unwrap()).unwrap();
        let found = zip.file_names().any(|n| n.ends_with("marker.txt"));
        found
    });
    let (new_file, old_file) = (base.join("world/new.txt").is_file(), base.join("world/marker.txt").exists());
    clean(&id, &source);
    assert_eq!(result, Ok("world".to_string()));
    assert_eq!((mine.len(), archived), (1, Some(true)));
    assert!(new_file && !old_file);
}

#[test]
fn replace_without_backup_makes_no_backup() {
    let (id, base) = server_with_marker("without");
    let source = new_world("without");
    let result = importer::world(&id, &source, &replacing(false));
    let made = list_backups().iter().any(|b| b.server_id == id);
    let new_file = base.join("world/new.txt").is_file();
    clean(&id, &source);
    assert_eq!(result, Ok("world".to_string()));
    assert!(!made && new_file);
}

#[test]
fn a_zip_with_two_worlds_at_the_same_depth_takes_the_first_by_name() {
    let id = format!("test-depth-{}", std::process::id());
    let file = std::env::temp_dir().join(format!("mineshire-two-worlds-{}.zip", std::process::id()));
    let mut zip = zip::ZipWriter::new(fs::File::create(&file).unwrap());
    for entry in ["b/level.dat", "b/b.txt", "a/level.dat", "a/a.txt"] {
        zip.start_file(entry, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(b"x").unwrap();
    }
    zip.finish().unwrap();
    fs::create_dir_all(paths::server_dir(&id)).unwrap();
    let result = unpack_world(&id, &file, None);
    let has_a = paths::server_dir(&id).join("a/a.txt").is_file();
    let _ = fs::remove_dir_all(paths::server_dir(&id));
    let _ = fs::remove_file(&file);
    assert_eq!(result, Ok("a".to_string()));
    assert!(has_a);
}
