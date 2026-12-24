use super::pack::{names, open};
use super::*;
use crate::packs::MAX;
use std::io::Write;

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mineshire-pack-{}-{tag}", std::process::id()));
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

fn pack_bytes(dir: &Path) -> Vec<u8> {
    let path = dir.join("inner.zip");
    make_zip(&path, &[("pack.mcmeta", b"{}"), ("assets/minecraft/a.png", b"x")]);
    fs::read(path).unwrap()
}

fn names_of(zip: &Path) -> Vec<String> {
    let mut zip = open(zip).unwrap();
    names(&mut zip).unwrap()
}

fn cached(id: &str) -> PathBuf {
    paths::cache_dir().join(format!("world-pack-{id}.zip"))
}

#[test]
fn a_pack_beside_the_world_folder_is_found_and_stashed() {
    let dir = scratch("beside");
    let inner = pack_bytes(&dir);
    let source = dir.join("map.zip");
    make_zip(&source, &[("My Map/level.dat", b"x"), ("Pack.zip", &inner)]);
    let found = find_pack(&source).unwrap().unwrap();
    assert_eq!((found.kind.as_str(), found.entry.as_str(), found.name.as_str()), ("zip", "Pack.zip", "Pack"));
    let out = stash_pack(&source, &found.entry, "pack-test-beside").unwrap();
    assert!(names_of(&out).contains(&"pack.mcmeta".to_string()));
    let _ = fs::remove_file(out);
}

#[test]
fn resources_zip_inside_the_world_is_found() {
    let dir = scratch("inside");
    let inner = pack_bytes(&dir);
    let source = dir.join("map.zip");
    make_zip(&source, &[("World/level.dat", b"x"), ("World/resources.zip", &inner), ("Other.zip", &inner)]);
    assert_eq!(find_pack(&source).unwrap().unwrap().entry, "World/resources.zip");
}

#[test]
fn a_folder_pack_is_found_and_stashed_from_a_folder_world() {
    let dir = scratch("folder");
    let world = dir.join("World");
    fs::create_dir_all(&world).unwrap();
    fs::write(world.join("level.dat"), b"x").unwrap();
    let pack = dir.join("Pack");
    fs::create_dir_all(pack.join("assets")).unwrap();
    fs::write(pack.join("pack.mcmeta"), b"{}").unwrap();
    fs::write(pack.join("assets").join("a.png"), b"x").unwrap();
    let found = find_pack(&world).unwrap().unwrap();
    assert_eq!(found.kind, "folder");
    let out = stash_pack(&world, &found.entry, "pack-test-folder").unwrap();
    let names = names_of(&out);
    assert!(names.contains(&"pack.mcmeta".to_string()) && names.contains(&"assets/a.png".to_string()), "{names:?}");
    let _ = fs::remove_file(out);
}

#[test]
fn a_world_with_only_a_datapack_has_no_pack() {
    let dir = scratch("datapack");
    let source = dir.join("map.zip");
    make_zip(
        &source,
        &[
            ("World/level.dat", b"x"),
            ("World/datapacks/Thing/pack.mcmeta", b"{}"),
            ("World/datapacks/Thing/assets/a.png", b"x"),
            ("Loose/pack.mcmeta", b"{}"),
            ("Loose/data/minecraft/a.json", b"{}"),
        ],
    );
    assert_eq!(find_pack(&source).unwrap(), None);
}

#[test]
fn a_wrapped_pack_is_rewritten_with_pack_mcmeta_on_top() {
    let dir = scratch("wrapped");
    let source = dir.join("map.zip");
    make_zip(
        &source,
        &[("World/level.dat", b"x"), ("Wrap/Pack/pack.mcmeta", b"{}"), ("Wrap/Pack/assets/a.png", b"x"), ("Wrap/readme.txt", b"x")],
    );
    let found = find_pack(&source).unwrap().unwrap();
    assert_eq!((found.kind.as_str(), found.entry.as_str()), ("folder", "Wrap/Pack"));
    let out = stash_pack(&source, &found.entry, "pack-test-wrapped").unwrap();
    let mut names = names_of(&out);
    names.sort();
    assert_eq!(names, ["assets/a.png", "pack.mcmeta"]);
    let _ = fs::remove_file(out);
}

#[test]
fn a_pack_over_the_limit_is_refused_and_nothing_is_left() {
    let dir = scratch("big");
    let source = dir.join("map.zip");
    let mut zip = zip::ZipWriter::new(fs::File::create(&source).unwrap());
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).large_file(true);
    for name in ["World/level.dat", "Pack/pack.mcmeta"] {
        zip.start_file(name, options).unwrap();
        zip.write_all(b"x").unwrap();
    }
    zip.start_file("Pack/assets/big.bin", options).unwrap();
    let chunk = vec![0u8; 1024 * 1024];
    for _ in 0..101 {
        zip.write_all(&chunk).unwrap();
    }
    zip.finish().unwrap();
    let error = stash_pack(&source, "Pack", "pack-test-big").unwrap_err();
    assert!(error.contains("100 MB"), "{error}");
    assert!(!cached("pack-test-big").exists());

    let world = dir.join("World");
    let folder = dir.join("Folder");
    fs::create_dir_all(folder.join("assets")).unwrap();
    fs::create_dir_all(&world).unwrap();
    fs::write(world.join("level.dat"), b"x").unwrap();
    fs::write(folder.join("pack.mcmeta"), b"{}").unwrap();
    fs::File::create(folder.join("assets").join("big.bin")).unwrap().set_len(MAX + 1).unwrap();
    let error = stash_pack(&world, &folder.to_string_lossy(), "pack-test-big").unwrap_err();
    assert!(error.contains("100 MB"), "{error}");
    assert!(!cached("pack-test-big").exists());
}

#[test]
fn a_pack_with_names_that_climb_out_is_refused() {
    let dir = scratch("slip");
    for evil in ["Pack/../../evil.txt", "Pack/..\\..\\evil.txt", "Pack/C:/evil.txt"] {
        let source = dir.join("map.zip");
        make_zip(&source, &[("World/level.dat", b"x"), ("Pack/pack.mcmeta", b"{}"), ("Pack/assets/a.png", b"x"), (evil, b"x")]);
        assert!(stash_pack(&source, "Pack", "pack-test-slip").is_err(), "{evil} was accepted");
        assert!(!cached("pack-test-slip").exists());
    }
}

#[test]
fn a_differently_named_zip_inside_a_folder_world_is_found() {
    let dir = scratch("named-inside");
    let world = dir.join("World");
    fs::create_dir_all(&world).unwrap();
    fs::write(world.join("level.dat"), b"x").unwrap();
    fs::write(world.join("Bare Bones 1.21.11.zip"), pack_bytes(&dir)).unwrap();
    let found = find_pack(&world).unwrap().unwrap();
    assert_eq!((found.kind.as_str(), found.name.as_str()), ("zip", "Bare Bones 1.21.11"));
    let out = stash_pack(&world, &found.entry, "pack-test-named").unwrap();
    assert!(names_of(&out).contains(&"pack.mcmeta".to_string()));
    let _ = fs::remove_file(out);
}

#[test]
fn a_differently_named_zip_inside_a_zip_world_is_found() {
    let dir = scratch("named-inside-zip");
    let inner = pack_bytes(&dir);
    let source = dir.join("map.zip");
    make_zip(&source, &[("World/level.dat", b"x"), ("World/Bare Bones.zip", &inner)]);
    assert_eq!(find_pack(&source).unwrap().unwrap().entry, "World/Bare Bones.zip");
}
