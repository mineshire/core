use super::*;
use std::io::Write;

pub(super) fn folders_of(base: &Path, name: &str) -> Vec<(String, PathBuf)> {
    let mut folders = vec![(name.to_string(), base.join(name))];
    for path in dimensions_of(base, name) {
        folders.push((path.file_name().unwrap_or_default().to_string_lossy().into_owned(), path));
    }
    folders
}

pub(super) fn require_world(base: &Path, name: &str) -> Result<(), String> {
    paths::stays_inside(base, &base.join(plain(name)?))?;
    if base.join(plain(name)?).join("level.dat").is_file() {
        require_standalone(base, name)
    } else {
        Err("That world doesn’t exist.".into())
    }
}

pub fn delete_with_backup(id: &str, name: &str, backup: bool, running: bool) -> Result<(), String> {
    if backup && !running {
        create(id, name, false).map_err(|e| format!("Nothing was deleted, because the backup failed: {e}"))?;
    }
    delete(id, name, running)
}

pub fn start_over(id: &str, level_type: &str, seed: &str, backup: bool, running: bool) -> Result<String, String> {
    if backup && !running {
        let active = active_name(id)?;
        if folder(id, &active).is_ok() {
            create(id, &active, false).map_err(|e| format!("Nothing was changed, because the backup failed: {e}"))?;
        }
    }
    configure_new(id, level_type, seed, running)
}

fn require_stopped(running: bool, what: &str) -> Result<(), String> {
    if running {
        return Err(format!("Stop the server before {what}."));
    }
    Ok(())
}

fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("The world couldn’t be copied: {e}");
    fs::create_dir_all(to).map_err(fail)?;
    for entry in fs::read_dir(from).map_err(fail)?.flatten() {
        let kind = entry.file_type().map_err(fail)?;
        let target = to.join(entry.file_name());
        if kind.is_symlink() || entry.file_name() == "session.lock" {
            continue;
        }
        if kind.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), &target).map_err(fail)?;
        }
    }
    Ok(())
}

pub(super) fn taken(base: &Path, name: &str) -> bool {
    folders_of(base, name).iter().any(|(_, path)| path.exists()) || base.join(name).exists() || is_dimension(base, name)
}

pub(super) fn copy_name(base: &Path, name: &str) -> Result<String, String> {
    for n in 1..100 {
        let candidate = if n == 1 { format!("{name} copy") } else { format!("{name} copy {n}") };
        if candidate.len() > 64 {
            return Err("That world’s name is too long to make a copy. Rename it first.".into());
        }
        if !taken(base, &candidate) {
            return Ok(candidate);
        }
    }
    Err("There are too many copies of that world already.".into())
}

fn renamed(folder: &str, name: &str, new_name: &str) -> String {
    format!("{new_name}{}", &folder[name.len()..])
}

pub fn duplicate(id: &str, name: &str, running: bool) -> Result<String, String> {
    require_stopped(running, "copying a world")?;
    let _kept = crate::runtime::reserve(id)?;
    let base = dir(id)?;
    require_world(&base, name)?;
    let copy = copy_name(&base, name)?;
    let folders = folders_of(&base, name);
    for (folder, path) in &folders {
        if let Err(error) = copy_dir(path, &base.join(renamed(folder, name, &copy))) {
            for (folder, _) in &folders {
                let _ = fs::remove_dir_all(base.join(renamed(folder, name, &copy)));
            }
            return Err(error);
        }
    }
    Ok(copy)
}

pub fn rename(id: &str, name: &str, new_name: &str, running: bool) -> Result<(), String> {
    require_stopped(running, "renaming a world")?;
    let _kept = crate::runtime::reserve(id)?;
    let base = dir(id)?;
    require_world(&base, name)?;
    let new_name = plain(new_name.trim())?;
    if new_name.len() > 64 {
        return Err("That world name is too long.".into());
    }
    if new_name == name {
        return Ok(());
    }
    if taken(&base, new_name) {
        return Err(format!("A world called “{new_name}” already exists."));
    }
    let active = active_name(id)? == name;
    for (folder, path) in folders_of(&base, name) {
        fs::rename(&path, base.join(renamed(&folder, name, new_name))).map_err(|e| format!("The world couldn’t be renamed: {e}"))?;
    }
    if active {
        set_level_name(id, new_name)?;
    }
    Ok(())
}

fn add(zip: &mut zip::ZipWriter<fs::File>, path: &Path, name: &str, options: zip::write::SimpleFileOptions) -> Result<(), String> {
    let fail = |e: String| format!("The zip couldn’t be written: {e}");
    if fs::symlink_metadata(path).map_or(true, |m| !m.is_dir() && !m.is_file()) || name.ends_with("/session.lock") {
        return Ok(());
    }
    if path.is_dir() {
        zip.add_directory(format!("{name}/"), options).map_err(|e| fail(e.to_string()))?;
        for entry in fs::read_dir(path).map_err(|e| fail(e.to_string()))?.flatten() {
            add(zip, &entry.path(), &format!("{name}/{}", entry.file_name().to_string_lossy()), options)?;
        }
        return Ok(());
    }
    let Some(mut input) = paths::open_if_there(path).map_err(|e| fail(e.to_string()))? else { return Ok(()) };
    let large = input.metadata().is_ok_and(|m| m.len() > u64::from(u32::MAX));
    zip.start_file(name, options.large_file(large)).map_err(|e| fail(e.to_string()))?;
    std::io::copy(&mut input, zip).map_err(|e| fail(e.to_string()))?;
    zip.flush().map_err(|e| fail(e.to_string()))
}

pub(super) fn zip_folder(folders: &[(String, PathBuf)], dest: &Path) -> Result<(), String> {
    let out = fs::File::create(dest).map_err(|e| format!("The zip couldn’t be written: {e}"))?;
    let mut zip = zip::ZipWriter::new(out);
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (folder, path) in folders {
        add(&mut zip, path, folder, options)?;
    }
    zip.finish().map_err(|e| format!("The zip couldn’t be finished: {e}"))?;
    Ok(())
}

pub fn export(id: &str, name: &str, destination: &str, running: bool) -> Result<String, String> {
    require_stopped(running, "exporting a world")?;
    let _copying = crate::runtime::copying(id)?;
    let base = dir(id)?;
    require_world(&base, name)?;
    let mut dest = PathBuf::from(destination);
    if !dest.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
        dest.set_extension("zip");
    }
    if dest.starts_with(&base) {
        return Err("Choose a place outside the server’s own folder.".into());
    }
    let result = zip_folder(&folders_of(&base, name), &dest);
    if result.is_err() {
        let _ = fs::remove_file(&dest);
    }
    result.map(|()| dest.to_string_lossy().into_owned())
}

pub fn folder(id: &str, name: &str) -> Result<PathBuf, String> {
    let base = dir(id)?;
    require_world(&base, name)?;
    Ok(base.join(name))
}
