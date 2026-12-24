use serde::Serialize;
use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use super::paths;

#[derive(Serialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub added: usize,
    pub changed: usize,
    pub removed: usize,
    pub unchanged: usize,
}

fn key(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    if cfg!(windows) {
        text.to_lowercase()
    } else {
        text
    }
}

fn crc_of(path: &Path) -> std::io::Result<u32> {
    let mut file = fs::File::open(path)?;
    let mut hasher = crc32fast::Hasher::new();
    let mut buffer = vec![0u8; 256 * 1024];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok(hasher.finalize());
        }
        hasher.update(&buffer[..read]);
    }
}

#[derive(Default)]
struct Journal {
    created: Vec<PathBuf>,
    moved: Vec<(PathBuf, PathBuf)>,
}

impl Journal {
    fn undo(&self) {
        for path in self.created.iter().rev() {
            let _ = fs::remove_file(path);
        }
        for (original, saved) in self.moved.iter().rev() {
            if let Some(parent) = original.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::rename(saved, original);
        }
    }
}

fn set_aside(journal: &mut Journal, target: &Path, trash: &Path, file: &Path) -> Result<(), String> {
    let relative = file.strip_prefix(target).map_err(|e| e.to_string())?;
    let saved = trash.join(relative);
    if let Some(parent) = saved.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Couldn’t prepare the restore: {e}"))?;
    }
    fs::rename(file, &saved).map_err(|e| format!("Couldn’t replace “{}”: {e}", relative.display()))?;
    journal.moved.push((file.to_path_buf(), saved));
    Ok(())
}

fn walk(dir: &Path, files: &mut Vec<PathBuf>, dirs: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            dirs.push(entry.path());
            walk(&entry.path(), files, dirs);
        } else {
            files.push(entry.path());
        }
    }
}

fn run(archive: &Path, target: &Path, trash: &Path, journal: &mut Journal) -> Result<Stats, String> {
    let opened = fs::File::open(archive).map_err(|e| format!("The backup couldn’t be opened: {e}"))?;
    let mut zip = zip::ZipArchive::new(opened).map_err(|e| format!("That backup isn’t a valid zip file. ({e})"))?;
    super::download::vet_zip(&mut zip)?;

    let mut stats = Stats::default();
    let mut wanted: HashSet<String> = HashSet::new();

    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).map_err(|e| format!("The backup couldn’t be read. ({e})"))?;
        if entry.is_dir() {
            continue;
        }
        let relative = entry
            .enclosed_name()
            .ok_or("This backup holds a file with an unsafe path, so it wasn’t restored.")?;
        let destination = target.join(&relative);
        paths::stays_inside(target, &destination)?;
        wanted.insert(key(&relative));

        let existing = match fs::symlink_metadata(&destination) {
            Ok(meta) if meta.is_file() => Some(meta),
            Ok(_) => {
                return Err(format!("“{}” is a folder or shortcut on the server, but a file in the backup.", relative.display()));
            }
            Err(_) => None,
        };
        if let Some(meta) = &existing {
            if meta.len() == entry.size() && crc_of(&destination).ok() == Some(entry.crc32()) {
                stats.unchanged += 1;
                continue;
            }
        }
        if existing.is_some() {
            set_aside(journal, target, trash, &destination)?;
            stats.changed += 1;
        } else {
            stats.added += 1;
        }
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Couldn’t make “{}”: {e}", parent.display()))?;
        }
        let mut out = fs::File::create(&destination).map_err(|e| format!("Couldn’t write “{}”: {e}", relative.display()))?;
        journal.created.push(destination.clone());
        super::download::copy_entry(&mut entry, &mut out).map_err(|e| format!("Couldn’t write “{}”: {e}", relative.display()))?;
    }

    let mut files = Vec::new();
    let mut dirs = Vec::new();
    walk(target, &mut files, &mut dirs);
    for file in files {
        let Ok(relative) = file.strip_prefix(target) else { continue };
        if !wanted.contains(&key(relative)) {
            set_aside(journal, target, trash, &file)?;
            stats.removed += 1;
        }
    }
    dirs.sort_by_key(|d| std::cmp::Reverse(d.components().count()));
    for dir in dirs {
        let _ = fs::remove_dir(&dir);
    }
    Ok(stats)
}

pub fn apply(archive: &Path, target: &Path, trash: &Path) -> Result<Stats, String> {
    let _ = fs::remove_dir_all(trash);
    let mut journal = Journal::default();
    let result = run(archive, target, trash, &mut journal);
    if result.is_err() {
        journal.undo();
    }
    let _ = fs::remove_dir_all(trash);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mineshire-restore-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn zip_of(path: &Path, files: &[(&str, &str)]) {
        let mut writer = zip::ZipWriter::new(fs::File::create(path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for (name, body) in files {
            writer.start_file(*name, options).unwrap();
            writer.write_all(body.as_bytes()).unwrap();
        }
        writer.finish().unwrap();
    }

    fn put(root: &Path, name: &str, body: &str) {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    }

    #[test]
    fn only_what_differs_is_written() {
        let base = scratch("diff");
        let target = base.join("server");
        put(&target, "same.txt", "same");
        put(&target, "world/level.dat", "new world");
        put(&target, "world/extra/new.dat", "added since");
        put(&target, "plugins/old.jar", "old");
        let archive = base.join("b.zip");
        zip_of(&archive, &[("same.txt", "same"), ("world/level.dat", "old world"), ("config/a.yml", "a: 1")]);

        let stats = apply(&archive, &target, &base.join("trash")).unwrap();

        assert_eq!(stats, Stats { added: 1, changed: 1, removed: 2, unchanged: 1 });
        assert_eq!(fs::read_to_string(target.join("world/level.dat")).unwrap(), "old world");
        assert_eq!(fs::read_to_string(target.join("config/a.yml")).unwrap(), "a: 1");
        assert!(!target.join("plugins/old.jar").exists());
        assert!(!target.join("world/extra").exists());
        assert!(!base.join("trash").exists());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_failure_puts_everything_back() {
        let base = scratch("undo");
        let target = base.join("server");
        put(&target, "a.txt", "current");
        put(&target, "b/inner.txt", "keep");
        put(&target, "gone.txt", "also keep");
        let archive = base.join("b.zip");
        zip_of(&archive, &[("a.txt", "from backup"), ("b", "a file")]);

        assert!(apply(&archive, &target, &base.join("trash")).is_err());

        assert_eq!(fs::read_to_string(target.join("a.txt")).unwrap(), "current");
        assert_eq!(fs::read_to_string(target.join("b/inner.txt")).unwrap(), "keep");
        assert_eq!(fs::read_to_string(target.join("gone.txt")).unwrap(), "also keep");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_path_that_climbs_out_is_refused_before_anything_changes() {
        let base = scratch("climb");
        let target = base.join("server");
        put(&target, "a.txt", "current");
        let archive = base.join("b.zip");
        zip_of(&archive, &[("a.txt", "from backup"), ("../evil.txt", "x")]);

        assert!(apply(&archive, &target, &base.join("trash")).is_err());

        assert_eq!(fs::read_to_string(target.join("a.txt")).unwrap(), "current");
        assert!(!base.join("evil.txt").exists());
        let _ = fs::remove_dir_all(&base);
    }
}
