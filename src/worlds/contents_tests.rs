use super::contents::contents;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mineshire-contents-{}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn make_zip(path: &Path, files: &[(&str, &[u8])]) {
    let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
    for (name, data) in files {
        zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap();
}

#[test]
fn a_zip_lists_folder_and_zip_datapacks_only() {
    let dir = scratch("zip");
    let source = dir.join("map.zip");
    make_zip(
        &source,
        &[
            ("My Map/level.dat", b"x"),
            ("My Map/datapacks/folder-pack/pack.mcmeta", b"{}"),
            ("My Map/datapacks/folder-pack/data/a.json", b"12345"),
            ("My Map/datapacks/other.zip", b"zipdata"),
            ("My Map/datapacks/not-a-pack/readme.txt", b"hi"),
        ],
    );
    let found = contents(&source).unwrap();
    let names: Vec<_> = found.datapacks.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, vec!["folder-pack", "other.zip"]);
    assert_eq!(found.datapacks[0].size, 7);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_zip_with_the_world_at_its_root_is_read() {
    let dir = scratch("root");
    let source = dir.join("map.zip");
    make_zip(&source, &[("level.dat", b"x"), ("datapacks/p/pack.mcmeta", b"{}")]);
    let found = contents(&source).unwrap();
    assert_eq!(found.datapacks.len(), 1);
    assert_eq!(found.datapacks[0].name, "p");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_world_without_datapacks_has_none() {
    let dir = scratch("none");
    let source = dir.join("map.zip");
    make_zip(&source, &[("World/level.dat", b"x")]);
    assert!(contents(&source).unwrap().datapacks.is_empty());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn an_unpacked_folder_lists_its_datapacks_and_needs_a_level_dat() {
    let dir = scratch("folder");
    let world = dir.join("World");
    fs::create_dir_all(world.join("datapacks/good")).unwrap();
    fs::create_dir_all(world.join("datapacks/plain")).unwrap();
    fs::write(world.join("level.dat"), b"x").unwrap();
    fs::write(world.join("datapacks/good/pack.mcmeta"), b"{}").unwrap();
    fs::write(world.join("datapacks/z.zip"), b"zz").unwrap();
    let found = contents(&world).unwrap();
    let names: Vec<_> = found.datapacks.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, vec!["good", "z.zip"]);

    fs::remove_file(world.join("level.dat")).unwrap();
    assert!(contents(&world).unwrap().datapacks.is_empty());
    let _ = fs::remove_dir_all(dir);
}
