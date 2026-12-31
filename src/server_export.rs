use std::fs;
use std::path::{Path, PathBuf};
use crate::host::Host;

use super::{meta, paths};

fn collect(dir: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            collect(&entry.path(), files);
        } else if kind.is_file() {
            files.push(entry.path());
        }
    }
}

fn folder_name(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '-' } else { c })
        .collect();
    let clean = clean.trim().trim_matches('.').to_string();
    if clean.is_empty() { "server".into() } else { clean }
}

pub async fn run(app: Host, id: String, destination: String, running: bool) -> Result<String, String> {
    if running {
        return Err("Stop the server before exporting it, so the files are in one piece.".into());
    }
    if !paths::valid_id(&id) {
        return Err("Unknown server.".into());
    }
    let source = paths::server_dir(&id);
    let settings = meta::read(&id)?;

    let mut dest = PathBuf::from(destination);
    if !dest.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
        dest.set_extension("zip");
    }
    if dest.starts_with(&source) {
        return Err("Choose a place outside the server’s own folder.".into());
    }

    let _copying = super::runtime::copying(&id)?;
    let top = folder_name(&settings.name);
    let key = id.clone();
    let finished = dest.clone();
    crate::rt::spawn_blocking(move || -> Result<(), String> {
        let mut files = Vec::new();
        collect(&source, &mut files);
        if files.is_empty() {
            return Err("There is nothing in this server to export yet.".into());
        }
        let part = dest.with_extension("zip.part");
        let write = || -> Result<(), String> {
            let out = fs::File::create(&part).map_err(|e| format!("The zip couldn’t be written there: {e}"))?;
            let mut zip = zip::ZipWriter::new(out);
            let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            let total = files.len();
            for (index, path) in files.iter().enumerate() {
                let relative = path.strip_prefix(&source).map_err(|e| e.to_string())?.to_string_lossy().replace('\\', "/");
                let Some(mut input) = paths::open_if_there(path).map_err(|e| format!("A file couldn’t be read: {e}"))? else { continue };
                let large = input.metadata().is_ok_and(|m| m.len() > u64::from(u32::MAX));
                zip.start_file(format!("{top}/{relative}"), options.large_file(large)).map_err(|e| format!("The zip couldn’t be written: {e}"))?;
                std::io::copy(&mut input, &mut zip).map_err(|e| format!("The zip couldn’t be written: {e}"))?;
                let _ = app.emit("export://progress", serde_json::json!({ "serverId": key, "fraction": (index + 1) as f64 / total as f64 }));
            }
            zip.finish().map_err(|e| format!("The zip couldn’t be finished: {e}"))?;
            Ok(())
        };
        let result = write().and_then(|()| {
            let _ = fs::remove_file(&dest);
            fs::rename(&part, &dest).map_err(|e| format!("The zip couldn’t be saved: {e}"))
        });
        if result.is_err() {
            let _ = fs::remove_file(&part);
        }
        result
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(finished.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names_are_safe() {
        assert_eq!(folder_name("My: Server/1"), "My- Server-1");
        assert_eq!(folder_name("..."), "server");
    }
}
