use std::path::PathBuf;

pub fn root() -> PathBuf {
    dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join(".mineshire")
}

pub fn servers_dir() -> PathBuf {
    root().join("servers")
}

pub fn server_dir(id: &str) -> PathBuf {
    servers_dir().join(id)
}

pub fn java_dir(major: u32) -> PathBuf {
    root().join("java").join(major.to_string())
}

pub fn game_dir() -> PathBuf {
    root().join("game")
}

pub fn instance_dir(id: &str) -> PathBuf {
    root().join("instances").join(id)
}

pub fn cache_dir() -> PathBuf {
    root().join("cache")
}

pub fn backups_dir() -> PathBuf {
    root().join("backups")
}

pub fn playit_dir() -> PathBuf {
    root().join("playit")
}

pub fn playit_bin() -> PathBuf {
    if cfg!(windows) {
        playit_dir().join("playitd.exe")
    } else {
        playit_dir().join("playit")
    }
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

pub fn stays_inside(base: &std::path::Path, path: &std::path::Path) -> Result<(), String> {
    let Ok(root) = base.canonicalize() else { return Ok(()) };
    let Some(existing) = path.ancestors().find(|p| p.symlink_metadata().is_ok()) else { return Ok(()) };
    let Ok(real) = existing.canonicalize() else {
        return Err("That path is a broken shortcut, so Mineshire won’t write through it.".into());
    };
    if real.starts_with(&root) {
        Ok(())
    } else {
        Err("That path leads outside the server folder through a shortcut, so Mineshire won’t touch it.".into())
    }
}

pub fn inside(base: &std::path::Path, relative: &str) -> Result<PathBuf, String> {
    let path = std::path::Path::new(relative);
    let safe = path
        .components()
        .all(|c| matches!(c, std::path::Component::Normal(_)));
    if relative.is_empty() || !safe {
        return Err(format!("“{relative}” is not a valid path inside the server folder."));
    }
    Ok(base.join(path))
}

const MOST_OWN: u64 = 64 * 1024 * 1024;

pub fn open_own(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(not(unix))]
    if std::fs::symlink_metadata(path)?.file_type().is_symlink() {
        return Err(std::io::Error::other("it is a shortcut to somewhere else"));
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(std::io::Error::other("it isn’t a normal file"));
    }
    Ok(file)
}

pub fn open_if_there(path: &std::path::Path) -> std::io::Result<Option<std::fs::File>> {
    match open_own(path) {
        Ok(file) => Ok(Some(file)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

pub fn read_up_to(path: &std::path::Path, most: u64) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let fail = |e: std::io::Error| format!("The file couldn’t be read: {e}");
    if std::fs::symlink_metadata(path).map_err(fail)?.file_type().is_symlink() {
        return Err("That file is a shortcut to somewhere else, so Mineshire won’t use it.".into());
    }
    let mut bytes = Vec::new();
    open_own(path).map_err(fail)?.take(most + 1).read_to_end(&mut bytes).map_err(fail)?;
    if bytes.len() as u64 > most {
        return Err("That file is far larger than it should be, so Mineshire won’t read it.".into());
    }
    Ok(bytes)
}

pub fn read_own(path: &std::path::Path) -> Result<Vec<u8>, String> {
    read_up_to(path, MOST_OWN)
}

pub fn read_own_text(path: &std::path::Path) -> Option<String> {
    String::from_utf8(read_own(path).ok()?).ok()
}

pub fn replace_file(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let count = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let part = path.with_file_name(format!(".{name}.{}-{count}.part", crate::runtime::now_ms()));
    let mut file = std::fs::File::create_new(&part)?;
    let written = (|| {
        if let Ok(old) = std::fs::symlink_metadata(path) {
            if old.is_file() {
                file.set_permissions(old.permissions())?;
            }
        }
        file.write_all(bytes)?;
        drop(file);
        std::fs::rename(&part, path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    written
}

fn retry_remove(dir: &std::path::Path, tries: u32) -> std::io::Result<()> {
    let gone = |result: &std::io::Result<()>| match result {
        Ok(()) => true,
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    };
    let mut result = std::fs::remove_dir_all(dir);
    for _ in 1..tries {
        if gone(&result) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
        result = std::fs::remove_dir_all(dir);
    }
    if gone(&result) {
        Ok(())
    } else {
        result
    }
}

pub fn remove_dir(dir: &std::path::Path) -> std::io::Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    let name = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let aside = dir.with_file_name(format!("{name}.deleting"));
    let _ = retry_remove(&aside, 1);
    for _ in 0..8 {
        if std::fs::rename(dir, &aside).is_ok() {
            let _ = retry_remove(&aside, 20);
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    retry_remove(dir, 8)
}

fn holds_no_files(dir: &std::path::Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else { return false };
    entries.flatten().all(|e| e.file_type().is_ok_and(|t| t.is_dir() && holds_no_files(&e.path())))
}

pub fn sweep_servers() {
    let Ok(entries) = std::fs::read_dir(servers_dir()) else { return };
    for entry in entries.flatten() {
        let (path, name) = (entry.path(), entry.file_name().to_string_lossy().to_string());
        let empty_shell = valid_id(&name) && path.is_dir() && !path.join("server.json").exists() && holds_no_files(&path);
        if name.ends_with(".deleting") || empty_shell {
            let _ = retry_remove(&path, 4);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_removed_by_name_and_a_stray_deleting_folder_is_finished() {
        let base = std::env::temp_dir().join("mineshire-remove-dir-test");
        let _ = std::fs::remove_dir_all(&base);
        let gone = base.join("one");
        std::fs::create_dir_all(gone.join("world").join("region")).unwrap();
        std::fs::write(gone.join("world").join("level.dat"), b"x").unwrap();
        std::fs::create_dir_all(base.join("two.deleting")).unwrap();
        assert!(remove_dir(&gone).is_ok());
        assert!(!gone.exists() && !base.join("one.deleting").exists());
        assert!(remove_dir(&base.join("never-existed")).is_ok());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn only_folders_without_files_count_as_empty() {
        let base = std::env::temp_dir().join("mineshire-holds-no-files-test");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("a").join("b")).unwrap();
        assert!(holds_no_files(&base));
        std::fs::write(base.join("a").join("b").join("keep.txt"), b"x").unwrap();
        assert!(!holds_no_files(&base));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_new_file_in_a_real_folder_is_fine_and_a_path_outside_is_not() {
        let base = std::env::temp_dir().join("mineshire-stays-inside-test");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("a")).unwrap();
        assert!(stays_inside(&base, &base.join("a").join("new").join("file.txt")).is_ok());
        assert!(stays_inside(&base, &base.join("..").join("elsewhere")).is_err());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn only_normal_files_are_read_and_a_pipe_never_blocks() {
        let base = std::env::temp_dir().join(format!("mineshire-read-own-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join("real.txt"), b"hello").unwrap();
        std::os::unix::fs::symlink(base.join("real.txt"), base.join("link.txt")).unwrap();
        assert!(std::process::Command::new("mkfifo").arg(base.join("pipe")).status().unwrap().success());
        assert_eq!(read_own(&base.join("real.txt")).unwrap(), b"hello");
        assert!(read_up_to(&base.join("real.txt"), 4).is_err());
        assert!(read_own(&base.join("link.txt")).is_err());
        assert!(read_own(&base.join("pipe")).is_err());
        assert!(open_own(&base).is_err());
        assert!(open_if_there(&base.join("gone.txt")).unwrap().is_none());
        let _ = std::fs::remove_dir_all(&base);
    }
}
