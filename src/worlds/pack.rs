use serde::Serialize;
use std::fs;
use std::io::{Cursor, Read, Seek};
use std::path::{Path, PathBuf};

use super::{dir_size, manage::zip_folder};
use crate::{packs::MAX, paths};

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorldPack {
    pub kind: String,
    pub entry: String,
    pub name: String,
    pub size: u64,
}

const BAD_ZIP: &str = "That zip file couldn’t be read.";
const UNSAFE: &str = "That resource pack has file names that aren’t safe, so it wasn’t used.";
const TOO_BIG: &str = "A pack can be 100 MB at most.";

fn is_zip(name: &str) -> bool { name.to_lowercase().ends_with(".zip") }

fn safe(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('/') && !name.contains(':') && !name.split('/').any(|part| part == "..")
}

fn depth(dir: &str) -> usize { dir.matches('/').count() }

pub(super) fn open(path: &Path) -> Result<zip::ZipArchive<fs::File>, String> {
    zip::ZipArchive::new(fs::File::open(path).map_err(|_| BAD_ZIP.to_string())?).map_err(|_| BAD_ZIP.to_string())
}

pub(super) fn names<R: Read + Seek>(zip: &mut zip::ZipArchive<R>) -> Result<Vec<String>, String> {
    (0..zip.len())
        .map(|i| zip.by_index_raw(i).map(|e| e.name().replace('\\', "/")).map_err(|_| BAD_ZIP.to_string()))
        .collect()
}

fn pack_dirs(names: &[String]) -> Vec<String> {
    let mut dirs: Vec<String> = names
        .iter()
        .filter_map(|name| {
            let dir = if name == "pack.mcmeta" { "" } else { name.strip_suffix("/pack.mcmeta")? };
            let assets = if dir.is_empty() { "assets/".to_string() } else { format!("{dir}/assets/") };
            let datapack = dir.split('/').any(|part| part.eq_ignore_ascii_case("datapacks"));
            (!datapack && names.iter().any(|other| other.starts_with(&assets))).then(|| dir.to_string())
        })
        .collect();
    dirs.sort_by(|a, b| (depth(a), a).cmp(&(depth(b), b)));
    dirs
}

pub(super) fn world_root(names: &[String]) -> Option<String> {
    let roots = names.iter().filter_map(|name| if name == "level.dat" { Some("") } else { name.strip_suffix("/level.dat") });
    roots.min_by(|a, b| (depth(a), *a).cmp(&(depth(b), *b))).map(str::to_string)
}

fn dir_of(name: &str) -> &str { name.rsplit_once('/').map_or("", |(dir, _)| dir) }

fn stem(name: &str) -> String { Path::new(name).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default() }

fn read_inner<R: Read + Seek>(zip: &mut zip::ZipArchive<R>, names: &[String], name: &str) -> Result<Vec<u8>, String> {
    let index = names.iter().position(|n| n == name).ok_or(BAD_ZIP)?;
    let mut bytes = Vec::new();
    zip.by_index(index).map_err(|_| BAD_ZIP.to_string())?.take(MAX + 1).read_to_end(&mut bytes).map_err(|_| BAD_ZIP.to_string())?;
    if bytes.len() as u64 > MAX { Err(TOO_BIG.into()) } else { Ok(bytes) }
}

fn find_in_zip(source: &Path) -> Result<Option<WorldPack>, String> {
    let mut zip = open(source)?;
    let list = names(&mut zip)?;
    let Some(root) = world_root(&list) else { return Ok(None) };
    let resources = if root.is_empty() { "resources.zip".to_string() } else { format!("{root}/resources.zip") };
    let beside = dir_of(&root).to_string();
    let holds_pack = |zip: &mut zip::ZipArchive<fs::File>, name: &String| -> Option<WorldPack> {
        let size = zip.by_index_raw(list.iter().position(|n| n == name)?).ok()?.size();
        let holds = if size > MAX {
            *name == resources
        } else {
            let inner = read_inner(zip, &list, name).ok().and_then(|bytes| zip::ZipArchive::new(Cursor::new(bytes)).ok());
            inner.and_then(|mut inner| names(&mut inner).ok()).is_some_and(|inner| !pack_dirs(&inner).is_empty())
        };
        holds.then(|| WorldPack { kind: "zip".into(), entry: name.clone(), name: stem(name), size })
    };

    let mut zips: Vec<&String> = list.iter().filter(|n| is_zip(n) && **n != resources && (dir_of(n) == beside || dir_of(n) == root)).collect();
    zips.sort();
    zips.splice(0..0, list.contains(&resources).then_some(&resources));
    if let Some(pack) = zips.into_iter().find_map(|name| holds_pack(&mut zip, name)) {
        return Ok(Some(pack));
    }
    let dir = pack_dirs(&list).into_iter().find(|dir| !dir.is_empty() && *dir != root && !root.starts_with(&format!("{dir}/")));
    Ok(dir.map(|dir| {
        let prefix = format!("{dir}/");
        let size = (0..list.len()).filter(|i| list[*i].starts_with(&prefix)).filter_map(|i| zip.by_index_raw(i).ok().map(|e| e.size())).sum();
        WorldPack { kind: "folder".into(), name: dir.rsplit('/').next().unwrap_or(&dir).to_string(), entry: dir, size }
    }))
}

fn folder_pack(dir: &Path) -> bool { dir.join("pack.mcmeta").is_file() && dir.join("assets").is_dir() }

fn zip_file_pack(path: &Path) -> Option<WorldPack> {
    let size = fs::metadata(path).ok()?.len();
    let mut zip = open(path).ok()?;
    pack_dirs(&names(&mut zip).ok()?).first()?;
    Some(WorldPack { kind: "zip".into(), entry: path.to_string_lossy().into_owned(), name: stem(&path.to_string_lossy()), size })
}

fn children(dir: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    all.sort();
    all
}

fn find_in_folder(source: &Path) -> Result<Option<WorldPack>, String> {
    if !source.join("level.dat").is_file() {
        return Ok(None);
    }
    if let Some(pack) = zip_file_pack(&source.join("resources.zip")) {
        return Ok(Some(pack));
    }
    let inside = children(source).into_iter().filter(|p| p.is_file() && is_zip(&p.to_string_lossy()));
    if let Some(pack) = inside.into_iter().find_map(|p| zip_file_pack(&p)) {
        return Ok(Some(pack));
    }
    let as_pack = |path: PathBuf| WorldPack {
        kind: "folder".into(),
        name: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        size: dir_size(&path),
        entry: path.to_string_lossy().into_owned(),
    };
    let mut stack = vec![source.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for child in children(&dir).into_iter().filter(|p| fs::symlink_metadata(p).is_ok_and(|m| m.is_dir())) {
            if child.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("datapacks")) {
                continue;
            }
            if folder_pack(&child) {
                return Ok(Some(as_pack(child)));
            }
            stack.push(child);
        }
    }
    let Some(parent) = source.parent() else { return Ok(None) };
    Ok(children(parent).into_iter().filter(|p| p != source).find_map(|path| {
        if path.is_dir() {
            folder_pack(&path).then(|| as_pack(path))
        } else {
            is_zip(&path.to_string_lossy()).then(|| zip_file_pack(&path)).flatten()
        }
    }))
}

pub fn find_pack(source: &Path) -> Result<Option<WorldPack>, String> {
    if source.is_dir() { find_in_folder(source) } else { find_in_zip(source) }
}

fn copy<R: Read + Seek>(zip: &mut zip::ZipArchive<R>, names: &[String], dir: &str, dest: &Path) -> Result<(), String> {
    let prefix = if dir.is_empty() { String::new() } else { format!("{dir}/") };
    let fail = |e: String| format!("The pack couldn’t be written: {e}");
    let mut out = zip::ZipWriter::new(fs::File::create(dest).map_err(|e| fail(e.to_string()))?);
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let (mut left, mut meta) = (MAX, false);
    for (i, name) in names.iter().enumerate() {
        let Some(rest) = name.strip_prefix(&prefix) else { continue };
        if rest.is_empty() || name.ends_with('/') {
            continue;
        }
        if !safe(name) {
            return Err(UNSAFE.into());
        }
        let mut file = zip.by_index(i).map_err(|_| BAD_ZIP.to_string())?;
        if file.is_symlink() {
            continue;
        }
        out.start_file(rest, options).map_err(|e| fail(e.to_string()))?;
        let copied = std::io::copy(&mut (&mut file).take(left + 1), &mut out).map_err(|e| fail(e.to_string()))?;
        if copied > left {
            return Err(TOO_BIG.into());
        }
        left -= copied;
        meta |= rest == "pack.mcmeta";
    }
    if !meta {
        return Err("That folder isn’t a resource pack.".into());
    }
    out.finish().map_err(|e| fail(e.to_string()))?;
    Ok(())
}

fn rewrite<R: Read + Seek>(mut zip: zip::ZipArchive<R>, dest: &Path) -> Result<(), String> {
    let names = names(&mut zip)?;
    let dir = pack_dirs(&names).into_iter().next().ok_or("That zip file isn’t a resource pack.")?;
    copy(&mut zip, &names, &dir, dest)
}

fn write(source: &Path, entry: &str, dest: &Path) -> Result<(), String> {
    if source.is_dir() {
        let path = PathBuf::from(entry);
        let inside = path.starts_with(source) || (path.parent().is_some() && path.parent() == source.parent());
        if !inside || path.components().any(|c| c == std::path::Component::ParentDir) {
            return Err("That resource pack isn’t part of this world.".into());
        }
        if !path.is_dir() {
            return rewrite(open(&path)?, dest);
        }
        if !folder_pack(&path) || dir_size(&path) > MAX {
            return Err("That folder isn’t a resource pack, or it is over 100 MB.".into());
        }
        let files: Vec<(String, PathBuf)> = children(&path).into_iter().filter_map(|p| Some((p.file_name()?.to_string_lossy().into_owned(), p))).collect();
        zip_folder(&files, dest)?;
        return if fs::metadata(dest).is_ok_and(|m| m.len() <= MAX) { Ok(()) } else { Err(TOO_BIG.into()) };
    }
    let mut outer = open(source)?;
    super::super::download::vet_zip(&mut outer)?;
    let names = names(&mut outer)?;
    if is_zip(entry) && names.iter().any(|n| n == entry) {
        let bytes = read_inner(&mut outer, &names, entry)?;
        return rewrite(zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| BAD_ZIP.to_string())?, dest);
    }
    if !pack_dirs(&names).iter().any(|d| d == entry) {
        return Err("That resource pack isn’t in this world.".into());
    }
    copy(&mut outer, &names, entry, dest)
}

pub fn stash_pack(source: &Path, entry: &str, server_id: &str) -> Result<PathBuf, String> {
    if !paths::valid_id(server_id) {
        return Err("Unknown server.".into());
    }
    fs::create_dir_all(paths::cache_dir()).map_err(|e| e.to_string())?;
    let dest = paths::cache_dir().join(format!("world-pack-{server_id}.zip"));
    let result = write(source, entry, &dest);
    if result.is_err() {
        let _ = fs::remove_file(&dest);
    }
    result.map(|()| dest)
}

pub fn drop_pack(server_id: &str) {
    if paths::valid_id(server_id) {
        let _ = fs::remove_file(paths::cache_dir().join(format!("world-pack-{server_id}.zip")));
    }
}
