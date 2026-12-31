use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use super::super::{paths, runtime::now_ms};
use super::{guard, read_real, resolve, MAX_TEXT_MB};

const KEEP: usize = 20;
const ENDING: &str = ".txt";

#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FileVersion {
    pub name: String,
    pub saved: u64,
    pub size: u64,
}

fn base(id: &str) -> PathBuf {
    paths::root().join("file-history").join(id)
}

fn dir(id: &str, relative: &str) -> Result<PathBuf, String> {
    let normal = relative.replace('\\', "/");
    let parts: Vec<&str> = normal.split('/').filter(|part| !part.is_empty() && *part != ".").collect();
    if parts.is_empty() {
        return Err("Choose a file inside the server.".into());
    }
    paths::inside(&base(id), &parts.join("/"))
}

fn parse(name: &str) -> Option<(u64, u64)> {
    let (replaced, saved) = name.strip_suffix(ENDING)?.split_once('-')?;
    let number = |text: &str| text.bytes().all(|b| b.is_ascii_digit()).then(|| text.parse().ok()).flatten();
    Some((number(replaced)?, number(saved)?))
}

fn versions(folder: &Path) -> Vec<(u64, FileVersion)> {
    let mut found: Vec<(u64, FileVersion)> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let (replaced, saved) = parse(&name)?;
            let meta = entry.metadata().ok().filter(|m| m.is_file())?;
            Some((replaced, FileVersion { name, saved, size: meta.len() }))
        })
        .collect();
    found.sort_by_key(|(replaced, _)| std::cmp::Reverse(*replaced));
    found
}

pub(crate) fn keep(id: &str, relative: &str, next: Option<&str>) {
    let _ = try_keep(id, relative, next);
}

fn try_keep(id: &str, relative: &str, next: Option<&str>) -> Result<(), String> {
    let path = resolve(id, relative)?;
    let Ok(meta) = fs::metadata(&path) else { return Ok(()) };
    if !meta.is_file() || meta.len() == 0 {
        return Ok(());
    }
    let old = String::from_utf8(read_real(&path, MAX_TEXT_MB * 1024 * 1024)?).map_err(|e| e.to_string())?;
    if next == Some(old.as_str()) {
        return Ok(());
    }
    let folder = dir(id, relative)?;
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let known = versions(&folder);
    let replaced = known.first().map_or(0, |(at, _)| at + 1).max(now_ms());
    let saved = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(replaced, |d| d.as_millis() as u64);
    fs::write(folder.join(format!("{replaced}-{saved}{ENDING}")), old).map_err(|e| e.to_string())?;
    for (_, extra) in known.iter().skip(KEEP - 1) {
        let _ = fs::remove_file(folder.join(&extra.name));
    }
    Ok(())
}

pub fn list(id: &str, relative: &str) -> Result<Vec<FileVersion>, String> {
    guard(relative)?;
    resolve(id, relative)?;
    Ok(versions(&dir(id, relative)?).into_iter().map(|(_, version)| version).collect())
}

pub fn read(id: &str, relative: &str, name: &str, max_mb: Option<u64>) -> Result<String, String> {
    guard(relative)?;
    resolve(id, relative)?;
    if parse(name).is_none() {
        return Err("That version doesn’t exist.".into());
    }
    let most = max_mb.unwrap_or(MAX_TEXT_MB).clamp(1, MAX_TEXT_MB) * 1024 * 1024;
    let file = dir(id, relative)?.join(name);
    if !file.is_file() {
        return Err("That version is no longer kept.".into());
    }
    String::from_utf8(paths::read_up_to(&file, most)?).map_err(|_| "This version isn’t text, so it can’t be shown here.".into())
}

pub(super) fn moved(id: &str, from: &str, to: &str) {
    let (Ok(from), Ok(to)) = (dir(id, from), dir(id, to)) else { return };
    if !from.is_dir() {
        return;
    }
    let same = matches!((fs::canonicalize(&from), fs::canonicalize(&to)), (Ok(a), Ok(b)) if a == b);
    if !same {
        let _ = fs::remove_dir_all(&to);
    }
    if let Some(parent) = to.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::rename(from, to);
}

pub(super) fn removed(id: &str, relative: &str) {
    if let Ok(folder) = dir(id, relative) {
        let _ = fs::remove_dir_all(folder);
    }
}

pub fn forget(id: &str) {
    if paths::valid_id(id) {
        let _ = fs::remove_dir_all(base(id));
    }
}

#[cfg(test)]
mod tests {
    use super::super::{delete, move_into, rename, write_text};
    use super::*;

    struct Fixture(String);

    impl Fixture {
        fn new(name: &str) -> Self {
            let id = format!("history-{name}-{}", std::process::id());
            fs::create_dir_all(paths::server_dir(&id).join("config")).unwrap();
            Self(id)
        }

        fn texts(&self, path: &str) -> Vec<String> {
            list(&self.0, path).unwrap().iter().map(|v| read(&self.0, path, &v.name, None).unwrap()).collect()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(paths::server_dir(&self.0));
            forget(&self.0);
        }
    }

    #[test]
    fn each_save_keeps_what_was_there_before() {
        let f = Fixture::new("save");
        write_text(&f.0, "config/a.yml", "one").unwrap();
        assert!(f.texts("config/a.yml").is_empty());
        write_text(&f.0, "config/a.yml", "two").unwrap();
        write_text(&f.0, "config/a.yml", "two").unwrap();
        write_text(&f.0, "config/a.yml", "three").unwrap();
        assert_eq!(f.texts("config/a.yml"), ["two", "one"]);
        assert_eq!(f.texts("config\\a.yml"), ["two", "one"]);
    }

    #[test]
    fn only_the_newest_twenty_stay() {
        let f = Fixture::new("limit");
        for n in 0..=25 {
            write_text(&f.0, "a.txt", &n.to_string()).unwrap();
        }
        let texts = f.texts("a.txt");
        assert_eq!(texts.len(), KEEP);
        assert_eq!((texts[0].as_str(), texts[KEEP - 1].as_str()), ("24", "5"));
    }

    #[test]
    fn versions_follow_a_rename_and_a_move_and_go_with_a_delete() {
        let f = Fixture::new("move");
        write_text(&f.0, "a.txt", "one").unwrap();
        write_text(&f.0, "a.txt", "two").unwrap();
        rename(&f.0, "a.txt", "b.txt").unwrap();
        assert!(f.texts("a.txt").is_empty());
        move_into(&f.0, "b.txt", "config").unwrap();
        rename(&f.0, "config", "settings").unwrap();
        assert_eq!(f.texts("settings/b.txt"), ["one"]);
        delete(&f.0, "settings").unwrap();
        assert!(f.texts("settings/b.txt").is_empty());
    }

    #[test]
    fn versions_survive_a_rename_to_the_same_folder() {
        let f = Fixture::new("same");
        write_text(&f.0, "a.txt", "one").unwrap();
        write_text(&f.0, "a.txt", "two").unwrap();
        moved(&f.0, "a.txt", "a.txt");
        assert_eq!(f.texts("a.txt"), ["one"]);
    }

    #[test]
    fn nothing_outside_the_history_can_be_read() {
        let f = Fixture::new("guard");
        write_text(&f.0, "a.txt", "one").unwrap();
        write_text(&f.0, "a.txt", "two").unwrap();
        for name in ["../a.txt", "1-2", "+1-2.txt", "x-1.txt", "/etc/passwd", "1-../../x.txt"] {
            assert!(read(&f.0, "a.txt", name, None).is_err(), "{name} slipped through");
        }
        assert!(list(&f.0, "../other/a.txt").is_err());
        assert!(list(&f.0, "server.json").is_err());
        assert!(list(&f.0, "").is_err());
    }

    #[test]
    fn a_file_that_is_not_text_is_saved_without_a_version() {
        let f = Fixture::new("binary");
        fs::write(paths::server_dir(&f.0).join("a.txt"), [0xff, 0xfe, 0x00]).unwrap();
        write_text(&f.0, "a.txt", "text").unwrap();
        assert!(f.texts("a.txt").is_empty());
    }
}
