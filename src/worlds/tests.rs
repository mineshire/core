use super::*;
use std::io::Write;
use super::manage::{copy_name, taken};

fn zip_with(entry: &str) -> PathBuf {
    let file = std::env::temp_dir().join(format!("mineshire-world-{}-{}.zip", std::process::id(), entry.len()));
    let mut zip = zip::ZipWriter::new(fs::File::create(&file).unwrap());
    zip.start_file(entry, zip::write::SimpleFileOptions::default()).unwrap();
    zip.write_all(b"x").unwrap();
    zip.finish().unwrap();
    file
}

#[test]
fn a_zip_whose_world_sits_on_another_drive_is_refused() {
    for entry in ["C:/elsewhere/level.dat", "/rooted/level.dat", "a/../level.dat"] {
        let file = zip_with(entry);
        let result = unpack_world("some-server-1234", &file, None);
        let _ = fs::remove_file(&file);
        assert!(result.is_err(), "{entry} was accepted");
    }
}

fn level_dat(folder: &Path, data: Vec<(&str, crate::nbt::Tag)>) {
    use crate::nbt::{write_raw, Tag};
    use flate2::{write::GzEncoder, Compression};
    let data: std::collections::HashMap<String, Tag> = data.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    let root = std::collections::HashMap::from([("Data".to_string(), Tag::Compound(data))]);
    fs::create_dir_all(folder).unwrap();
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(&write_raw(&root)).unwrap();
    fs::write(folder.join("level.dat"), gz.finish().unwrap()).unwrap();
}

#[test]
fn a_world_tells_its_mode_difficulty_version_and_age() {
    use crate::nbt::Tag;
    let folder = std::env::temp_dir().join(format!("mineshire-details-{}", std::process::id()));
    level_dat(
        &folder,
        vec![
            ("GameType", Tag::Int(1)),
            ("Difficulty", Tag::Byte(3)),
            ("hardcore", Tag::Byte(1)),
            ("LastPlayed", Tag::Long(1_700_000_000_000)),
            ("DayTime", Tag::Long(24_000 * 5 + 100)),
            ("SpawnX", Tag::Int(12)),
            ("SpawnY", Tag::Int(64)),
            ("SpawnZ", Tag::Int(-3)),
            ("Version", Tag::Compound(std::collections::HashMap::from([("Name".to_string(), Tag::Text("1.21.4".into()))]))),
        ],
    );
    let details = details_of(&folder).unwrap();
    let _ = fs::remove_dir_all(&folder);
    assert_eq!(details.game_mode.as_deref(), Some("creative"));
    assert_eq!(details.difficulty.as_deref(), Some("hard"));
    assert_eq!(details.hardcore, Some(true));
    assert_eq!(details.version.as_deref(), Some("1.21.4"));
    assert_eq!(details.last_played, Some(1_700_000_000_000));
    assert_eq!(details.days, Some(5));
    assert_eq!(details.spawn, Some((12, 64, -3)));
}

#[test]
fn what_the_file_does_not_say_stays_empty() {
    let folder = std::env::temp_dir().join(format!("mineshire-empty-details-{}", std::process::id()));
    level_dat(&folder, vec![]);
    let details = details_of(&folder).unwrap();
    let _ = fs::remove_dir_all(&folder);
    assert!(details.game_mode.is_none() && details.difficulty.is_none() && details.spawn.is_none() && details.days.is_none());
}

#[test]
fn a_copy_gets_a_free_name_and_keeps_the_nether() {
    let base = std::env::temp_dir().join(format!("mineshire-copy-{:?}-{}", std::thread::current().id(), std::process::id()));
    level_dat(&base.join("world"), vec![]);
    fs::create_dir_all(base.join("world_nether")).unwrap();
    fs::write(base.join("world_nether").join("a.txt"), b"x").unwrap();
    assert_eq!(copy_name(&base, "world").unwrap(), "world copy");
    level_dat(&base.join("world copy"), vec![]);
    assert_eq!(copy_name(&base, "world").unwrap(), "world copy 2");
    assert!(taken(&base, "world_nether"));
    assert!(!taken(&base, "other"));
    let _ = fs::remove_dir_all(&base);
}

fn server_with_worlds(tag: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!("mineshire-kinds-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    for (folder, sign) in [
        ("world", "region"),
        ("world_nether", "DIM-1"),
        ("world_the_end", "DIM1"),
        ("survival", "region"),
        ("survival_nether", "DIM-1"),
        ("mining", "DIM-1"),
        ("arena", "DIM1"),
    ] {
        level_dat(&base.join(folder), vec![]);
        fs::create_dir_all(base.join(folder).join(sign)).unwrap();
    }
    base
}

#[test]
fn folders_are_told_apart_by_what_is_inside() {
    let base = server_with_worlds(&format!("{:?}", std::thread::current().id()));
    let kind = |name: &str| kind_of(&base.join(name)).map(Kind::as_str);
    assert_eq!(kind("world"), Some("overworld"));
    assert_eq!(kind("mining"), Some("nether"));
    assert_eq!(kind("arena"), Some("end"));
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn a_nether_named_after_a_world_belongs_to_it_and_others_stand_alone() {
    let base = server_with_worlds(&format!("{:?}", std::thread::current().id()));
    assert_eq!(link_of(&base, "world_nether").map(|(parent, _)| parent), Some("world".to_string()));
    assert_eq!(link_of(&base, "survival_nether").map(|(parent, _)| parent), Some("survival".to_string()));
    assert!(link_of(&base, "mining").is_none());
    assert!(link_of(&base, "arena").is_none());
    assert_eq!(linked(&base, "world").len(), 2);
    assert_eq!(linked(&base, "survival").len(), 1);
    assert!(require_standalone(&base, "world_nether").is_err());
    assert!(require_standalone(&base, "mining").is_ok());
    let _ = fs::remove_dir_all(&base);
}

fn compound(entries: Vec<(&str, crate::nbt::Tag)>) -> crate::nbt::Tag {
    crate::nbt::Tag::Compound(entries.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

#[test]
fn a_world_from_1_12_keeps_its_seed_in_random_seed() {
    use crate::nbt::Tag;
    let folder = std::env::temp_dir().join(format!("mineshire-old-{}", std::process::id()));
    level_dat(&folder, vec![("RandomSeed", Tag::Long(-77)), ("GameType", Tag::Int(0)), ("Difficulty", Tag::Byte(2)), ("Time", Tag::Long(48_000))]);
    let d = details_of(&folder).unwrap();
    let _ = fs::remove_dir_all(&folder);
    assert_eq!(d.seed.as_deref(), Some("-77"));
    assert_eq!(d.game_mode.as_deref(), Some("survival"));
    assert_eq!(d.difficulty.as_deref(), Some("normal"));
    assert_eq!(d.days, Some(2));
    assert!(d.version.is_none() && d.spawn.is_none());
}

#[test]
fn a_1_16_world_reads_the_seed_and_land_from_world_gen_settings() {
    use crate::nbt::Tag;
    let flat = compound(vec![("generator", compound(vec![("type", Tag::Text("minecraft:flat".into()))]))]);
    let settings = compound(vec![("seed", Tag::Long(99)), ("dimensions", compound(vec![("minecraft:overworld", flat)]))]);
    let folder = std::env::temp_dir().join(format!("mineshire-116-{}", std::process::id()));
    level_dat(&folder, vec![("WorldGenSettings", settings)]);
    let d = details_of(&folder).unwrap();
    let _ = fs::remove_dir_all(&folder);
    assert_eq!(d.seed.as_deref(), Some("99"));
    assert_eq!(d.level_type.as_deref(), Some("flat"));
}

#[test]
fn the_newer_spawn_form_and_text_modes_are_read() {
    use crate::nbt::Tag;
    let folder = std::env::temp_dir().join(format!("mineshire-new-{}", std::process::id()));
    level_dat(
        &folder,
        vec![
            ("GameType", Tag::Text("minecraft:Adventure".into())),
            ("Difficulty", Tag::Text("minecraft:hard".into())),
            ("spawn", compound(vec![("pos", Tag::Ints(vec![5, 70, -9]))])),
        ],
    );
    let d = details_of(&folder).unwrap();
    let _ = fs::remove_dir_all(&folder);
    assert_eq!(d.game_mode.as_deref(), Some("adventure"));
    assert_eq!(d.difficulty.as_deref(), Some("hard"));
    assert_eq!(d.spawn, Some((5, 70, -9)));
}

#[test]
fn an_unknown_mode_number_or_a_broken_file_never_fails_the_list() {
    use crate::nbt::Tag;
    let base = std::env::temp_dir().join(format!("mineshire-broken-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    level_dat(&base.join("odd"), vec![("GameType", Tag::Int(42)), ("Difficulty", Tag::Byte(-1))]);
    fs::create_dir_all(base.join("junk")).unwrap();
    fs::write(base.join("junk").join("level.dat"), b"not nbt at all").unwrap();
    fs::create_dir_all(base.join("empty")).unwrap();
    fs::write(base.join("empty").join("level.dat"), b"").unwrap();
    let odd = details_of(&base.join("odd")).unwrap();
    assert!(odd.game_mode.is_none() && odd.difficulty.is_none());
    assert!(details_of(&base.join("junk")).is_none());
    assert!(details_of(&base.join("empty")).is_none());
    assert!(details_of(&base.join("missing")).is_none());
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn a_world_with_nothing_inside_is_an_overworld_and_odd_names_are_refused() {
    let base = std::env::temp_dir().join(format!("mineshire-names-{}", std::process::id()));
    level_dat(&base.join("plain"), vec![]);
    assert!(kind_of(&base.join("plain")).is_none());
    assert!(link_of(&base, "_nether").is_none());
    assert!(plain("..").is_err() && plain("a/b").is_err() && plain(r"a\b").is_err() && plain("C:x").is_err());
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn a_world_backup_is_named_after_server_date_and_world() {
    assert_eq!(backup::file_name("My Server", "2026-11-08_21-30-00", "world_nether"), "My Server-2026-11-08_21-30-00-world_nether");
    assert_eq!(backup::file_name("a/b:c", "s", "x|y"), "a_b_c-s-x_y");
    assert_eq!(backup::file_name("", "s", ""), "server-s-world");
}

#[test]
fn a_world_comes_back_from_its_backup_with_its_nether_and_nothing_else_changes() {
    let base = std::env::temp_dir().join(format!("mineshire-wb-{:?}-{}", std::thread::current().id(), std::process::id()));
    let _ = fs::remove_dir_all(&base);
    level_dat(&base.join("world"), vec![]);
    fs::write(base.join("world").join("a.txt"), b"before").unwrap();
    level_dat(&base.join("world_nether"), vec![]);
    fs::write(base.join("keep.txt"), b"untouched").unwrap();
    let archive = base.join("backup.zip");
    manage::zip_folder(&manage::folders_of(&base, "world"), &archive).unwrap();
    fs::write(base.join("world").join("a.txt"), b"after").unwrap();
    fs::write(base.join("world").join("extra.txt"), b"new").unwrap();
    fs::remove_dir_all(base.join("world_nether")).unwrap();
    let restored = backup::unpack_folders(&archive, &base, &base.join(".staging")).unwrap();
    let text = |p: &str| fs::read_to_string(base.join(p)).ok();
    let result = (
        restored.len(),
        text("world/a.txt"),
        base.join("world/extra.txt").exists(),
        base.join("world_nether/level.dat").is_file(),
        text("keep.txt"),
    );
    let _ = fs::remove_dir_all(&base);
    assert_eq!(result, (2, Some("before".into()), false, true, Some("untouched".into())));
}

#[test]
fn a_backup_with_an_unsafe_name_is_refused() {
    for file in ["", "..", "a/b.zip", r"a\b.zip", "c:x.zip"] {
        assert!(backup::delete_backup("some-server-1234", file).is_err(), "{file}");
    }
}
