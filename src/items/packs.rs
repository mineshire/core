use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::UNIX_EPOCH;

const MAX_FILE: u64 = 4 * 1024 * 1024;
const KEPT_OPEN: usize = 24;

pub enum Pack {
    Zip(PathBuf),
    #[cfg(test)]
    Dir(PathBuf),
}

type Stamp = (u64, u64);
type Archive = zip::ZipArchive<fs::File>;

static OPEN: LazyLock<Mutex<HashMap<PathBuf, (Stamp, Archive)>>> = LazyLock::new(Default::default);
type Found = HashMap<String, Vec<PathBuf>>;
type Seen = (Vec<(String, Stamp)>, Found);

static INDEX: LazyLock<Mutex<HashMap<PathBuf, Seen>>> = LazyLock::new(Default::default);

fn stamp(path: &Path) -> Option<Stamp> {
    let meta = fs::metadata(path).ok().filter(|m| m.is_file())?;
    let changed = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs();
    Some((meta.len(), changed))
}

fn from_zip(path: &Path, name: &str) -> Option<Vec<u8>> {
    let now = stamp(path)?;
    let mut open = OPEN.lock().unwrap_or_else(|p| p.into_inner());
    if open.get(path).is_none_or(|(was, _)| *was != now) {
        if open.len() >= KEPT_OPEN {
            open.clear();
        }
        let archive = zip::ZipArchive::new(fs::File::open(path).ok()?).ok()?;
        open.insert(path.to_path_buf(), (now, archive));
    }
    let (_, archive) = open.get_mut(path)?;
    let entry = archive.by_name(name).ok()?;
    if entry.size() > MAX_FILE {
        return None;
    }
    let mut out = Vec::with_capacity(entry.size() as usize);
    entry.take(MAX_FILE).read_to_end(&mut out).ok()?;
    Some(out)
}

impl Pack {
    pub fn read(&self, name: &str) -> Option<Vec<u8>> {
        match self {
            Pack::Zip(path) => from_zip(path, name),
            #[cfg(test)]
            Pack::Dir(root) => {
                let path = root.join(name);
                (fs::metadata(&path).ok()?.len() <= MAX_FILE).then(|| fs::read(path).ok()).flatten()
            }
        }
    }
}

pub fn safe_name(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 200
        && text.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "_-./".contains(c))
        && !text.split('/').any(|part| part.is_empty() || part == "." || part == "..")
}

fn namespaces(jar: &Path) -> BTreeSet<String> {
    let Some(archive) = fs::File::open(jar).ok().and_then(|f| zip::ZipArchive::new(f).ok()) else {
        return BTreeSet::new();
    };
    archive
        .file_names()
        .filter_map(|name| name.strip_prefix("assets/")?.split_once('/').map(|(ns, _)| ns.to_string()))
        .filter(|ns| ns != "minecraft" && safe_name(ns))
        .collect()
}

pub fn mods(dir: &Path) -> Found {
    let mut jars: Vec<(String, Stamp)> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.to_ascii_lowercase().ends_with(".jar").then(|| Some((name, stamp(&e.path())?))).flatten()
        })
        .collect();
    jars.sort();
    let mut index = INDEX.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((seen, found)) = index.get(dir) {
        if *seen == jars {
            return found.clone();
        }
    }
    let mut found: Found = HashMap::new();
    for (name, _) in &jars {
        let path = dir.join(name);
        for ns in namespaces(&path) {
            found.entry(ns).or_default().push(path.clone());
        }
    }
    index.insert(dir.to_path_buf(), (jars, found.clone()));
    found
}

pub struct Assets {
    pub vanilla: Option<Pack>,
    pub mods: Found,
}

impl Assets {
    pub fn read(&self, ns: &str, rel: &str) -> Option<Vec<u8>> {
        if !safe_name(ns) || !safe_name(rel) {
            return None;
        }
        let name = format!("assets/{ns}/{rel}");
        if ns == "minecraft" {
            return self.vanilla.as_ref()?.read(&name);
        }
        self.mods.get(ns)?.iter().find_map(|jar| from_zip(jar, &name))
    }

    pub fn json(&self, ns: &str, rel: &str) -> Option<serde_json::Value> {
        serde_json::from_slice(&self.read(ns, rel)?).ok()
    }
}

pub fn split(name: &str) -> (&str, &str) {
    match name.split_once(':') {
        Some((ns, path)) => (ns, path),
        None => ("minecraft", name),
    }
}
