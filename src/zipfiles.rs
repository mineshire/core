use std::fs;
use std::path::{Path, PathBuf};

use super::{files, paths};

pub(crate) fn add(zip: &mut zip::ZipWriter<fs::File>, path: &Path, name: &str, options: zip::write::SimpleFileOptions) -> Result<(), String> {
    let fail = |e: String| format!("The zip couldn’t be written: {e}");
    let Ok(meta) = fs::symlink_metadata(path) else { return Ok(()) };
    if meta.is_dir() {
        zip.add_directory(format!("{name}/"), options).map_err(|e| fail(e.to_string()))?;
        for entry in fs::read_dir(path).map_err(|e| fail(e.to_string()))?.flatten() {
            add(zip, &entry.path(), &format!("{name}/{}", entry.file_name().to_string_lossy()), options)?;
        }
        return Ok(());
    }
    if !meta.is_file() {
        return Ok(());
    }
    let Some(mut input) = paths::open_if_there(path).map_err(|e| fail(e.to_string()))? else { return Ok(()) };
    let options = if meta.len() > u64::from(u32::MAX) { options.large_file(true) } else { options };
    zip.start_file(name, options).map_err(|e| fail(e.to_string()))?;
    std::io::copy(&mut input, zip).map_err(|e| fail(e.to_string()))?;
    Ok(())
}

fn free_name(dir: &Path, stem: &str) -> String {
    let mut n = 1;
    loop {
        let name = if n == 1 { format!("{stem}.zip") } else { format!("{stem} ({n}).zip") };
        if !dir.join(&name).exists() {
            return name;
        }
        n += 1;
    }
}

pub fn zip_entries(id: &str, folder: &str, names: &[String]) -> Result<String, String> {
    if names.is_empty() {
        return Err("Choose something to zip first.".into());
    }
    let dir = files::path_of(id, folder)?;
    let mut sources: Vec<(String, PathBuf)> = Vec::new();
    for name in names {
        if name.is_empty() || name.contains(['/', '\\']) || name == ".." {
            return Err("That name isn’t one this folder can hold.".into());
        }
        let path = dir.join(name);
        if !path.exists() {
            return Err(format!("“{name}” doesn’t exist any more."));
        }
        sources.push((name.clone(), path));
    }

    let stem = if names.len() == 1 { names[0].clone() } else { "Archive".to_string() };
    let zip_name = free_name(&dir, &stem);
    let dest = dir.join(&zip_name);
    let result = (|| {
        let out = fs::File::create(&dest).map_err(|e| format!("The zip couldn’t be written: {e}"))?;
        let mut zip = zip::ZipWriter::new(out);
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, path) in &sources {
            add(&mut zip, path, name, options)?;
        }
        zip.finish().map_err(|e| format!("The zip couldn’t be finished: {e}"))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&dest);
    }
    result.map(|()| zip_name)
}
