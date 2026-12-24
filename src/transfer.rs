use base64::Engine;
use serde::Serialize;
use std::collections::HashSet;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use super::{download, paths, zipfiles};

const PREFIX: &str = "upload:";
const PIECE: usize = 480 * 1024;
const STALE: Duration = Duration::from_secs(24 * 60 * 60);
const MOST_OUTGOING: usize = 12;
const LARGEST: u64 = 64 * 1024 * 1024 * 1024;

#[derive(Serialize)]
pub struct Packed {
    pub token: String,
    pub size: u64,
    pub names: Vec<String>,
}

#[derive(Serialize)]
pub struct Piece {
    pub data: String,
    pub length: u64,
}

#[derive(Clone, Copy)]
enum Side {
    Outgoing,
    Incoming,
}

fn folder(side: Side) -> PathBuf {
    paths::cache_dir().join(match side {
        Side::Outgoing => "outgoing",
        Side::Incoming => "uploads",
    })
}

fn checked(token: &str) -> Result<&str, String> {
    let plain = !token.is_empty() && token.len() <= 64 && token.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    plain.then_some(token).ok_or_else(|| "That upload isn’t one Mineshire started.".to_string())
}

fn archive(side: Side, token: &str) -> Result<PathBuf, String> {
    Ok(folder(side).join(format!("{}.zip", checked(token)?)))
}

fn sweep(side: Side) {
    for entry in fs::read_dir(folder(side)).into_iter().flatten().flatten() {
        let old = entry.metadata().and_then(|m| m.modified()).ok().and_then(|at| at.elapsed().ok()).is_some_and(|age| age > STALE);
        if !old {
            continue;
        }
        let path = entry.path();
        let _ = if path.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) };
    }
}

fn room() -> Result<(), String> {
    sweep(Side::Outgoing);
    if fs::read_dir(folder(Side::Outgoing)).into_iter().flatten().count() >= MOST_OUTGOING {
        return Err("Too many files are waiting to be downloaded here. Finish the other downloads, or try again tomorrow.".into());
    }
    Ok(())
}

pub fn fresh_token() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!("{:x}-{:x}-{:x}", super::runtime::now_ms(), std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))
}

fn weigh(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else { return 0 };
    if !meta.is_dir() {
        return if meta.file_type().is_symlink() { 0 } else { meta.len() };
    }
    fs::read_dir(path).into_iter().flatten().flatten().map(|entry| weigh(&entry.path())).sum()
}

pub fn size(sources: &[String]) -> u64 {
    sources.iter().map(|source| weigh(Path::new(source))).sum()
}

pub fn pack(sources: &[String]) -> Result<Packed, String> {
    if sources.is_empty() {
        return Err("Choose something to send first.".into());
    }
    let mut names = Vec::new();
    let mut seen = HashSet::new();
    for source in sources {
        let path = Path::new(source);
        let meta = fs::symlink_metadata(path).map_err(|_| format!("“{source}” can’t be read."))?;
        if meta.file_type().is_symlink() {
            return Err(format!("“{source}” is a link, so it wasn’t sent."));
        }
        let name = path.file_name().and_then(|n| n.to_str()).ok_or_else(|| format!("“{source}” has no name to send."))?.to_string();
        if !seen.insert(name.to_lowercase()) {
            return Err(format!("Two of the chosen items are called “{name}”. Send them one at a time."));
        }
        names.push(name);
    }

    room()?;
    fs::create_dir_all(folder(Side::Outgoing)).map_err(|e| format!("The files couldn’t be packed: {e}"))?;
    let token = fresh_token();
    let target = archive(Side::Outgoing, &token)?;
    let packed = (|| {
        let out = fs::File::create(&target).map_err(|e| format!("The files couldn’t be packed: {e}"))?;
        let mut zip = zip::ZipWriter::new(out);
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).large_file(true);
        for (source, name) in sources.iter().zip(&names) {
            zipfiles::add(&mut zip, Path::new(source), name, options)?;
        }
        zip.finish().map_err(|e| format!("The files couldn’t be packed: {e}"))?;
        fs::metadata(&target).map(|m| m.len()).map_err(|e| format!("The files couldn’t be packed: {e}"))
    })();
    match packed {
        Ok(size) => Ok(Packed { token, size, names }),
        Err(error) => {
            let _ = fs::remove_file(&target);
            Err(error)
        }
    }
}

pub fn read(token: &str, offset: u64) -> Result<Piece, String> {
    read_file(&archive(Side::Outgoing, token)?, offset)
}

pub fn read_file(path: &Path, offset: u64) -> Result<Piece, String> {
    let fail = |e: std::io::Error| format!("The file couldn’t be read: {e}");
    let mut file = fs::File::open(path).map_err(fail)?;
    file.seek(SeekFrom::Start(offset)).map_err(fail)?;
    let mut bytes = Vec::with_capacity(PIECE);
    file.take(PIECE as u64).read_to_end(&mut bytes).map_err(fail)?;
    Ok(Piece { length: bytes.len() as u64, data: base64::engine::general_purpose::STANDARD.encode(bytes) })
}

pub fn write(token: &str, offset: u64, data: &str) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("The device couldn’t save the upload: {e}");
    let target = archive(Side::Incoming, token)?;
    if offset > LARGEST {
        return Err("That upload is larger than Mineshire accepts.".into());
    }
    let bytes = base64::engine::general_purpose::STANDARD.decode(data).map_err(|_| "A piece of the upload arrived damaged.".to_string())?;
    if !target.exists() {
        sweep(Side::Incoming);
        fs::create_dir_all(folder(Side::Incoming)).map_err(fail)?;
    }
    let mut file = fs::OpenOptions::new().write(true).create(true).truncate(false).open(target).map_err(fail)?;
    file.seek(SeekFrom::Start(offset)).map_err(fail)?;
    file.write_all(&bytes).map_err(fail)
}

pub fn unpack(token: &str, size: Option<u64>) -> Result<(), String> {
    let zip = archive(Side::Incoming, token)?;
    let whole = size.is_none_or(|size| fs::metadata(&zip).is_ok_and(|m| m.len() == size));
    let result = if whole { download::unpack(&zip, &folder(Side::Incoming).join(token)) } else { Err("A piece of the upload is missing. Send the files again.".into()) };
    let _ = fs::remove_file(zip);
    result
}

pub fn discard(token: &str) -> Result<(), String> {
    for side in [Side::Outgoing, Side::Incoming] {
        let _ = fs::remove_file(archive(side, token)?);
    }
    let _ = fs::remove_dir_all(folder(Side::Incoming).join(token));
    Ok(())
}

pub fn reserve() -> Result<(String, PathBuf), String> {
    room()?;
    fs::create_dir_all(folder(Side::Outgoing)).map_err(|e| format!("There is no room to prepare the file: {e}"))?;
    let token = fresh_token();
    let target = archive(Side::Outgoing, &token)?;
    Ok((token, target))
}

pub fn outgoing(token: &str) -> Result<PathBuf, String> {
    archive(Side::Outgoing, token)
}

pub fn packed(token: &str) -> Result<Packed, String> {
    let size = fs::metadata(archive(Side::Outgoing, token)?).map_err(|e| format!("The file couldn’t be prepared: {e}"))?.len();
    Ok(Packed { token: token.to_string(), size, names: Vec::new() })
}

pub fn received(token: &str) -> Result<PathBuf, String> {
    let path = archive(Side::Incoming, token)?;
    path.is_file().then_some(path).ok_or_else(|| "The file didn’t arrive. Try again.".to_string())
}

pub fn move_received(token: &str, destination: &Path) -> Result<(), String> {
    let from = received(token)?;
    if fs::rename(&from, destination).is_ok() {
        return Ok(());
    }
    let part = destination.with_extension("zip.part");
    let copied = fs::copy(&from, &part).and_then(|_| fs::rename(&part, destination));
    if copied.is_err() {
        let _ = fs::remove_file(&part);
    }
    copied.map_err(|e| format!("The file couldn’t be saved: {e}"))?;
    let _ = fs::remove_file(from);
    Ok(())
}

pub fn keep(token: &str, destination: &str) -> Result<String, String> {
    let mut target = PathBuf::from(destination);
    if !target.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) {
        target.set_extension("zip");
    }
    move_received(token, &target)?;
    Ok(target.to_string_lossy().into_owned())
}

pub fn source(id: &str, given: &str) -> Result<PathBuf, String> {
    let refused = || "That file isn’t on this device. Send it from Mineshire again.".to_string();
    if let Some(rest) = given.strip_prefix(PREFIX) {
        let (token, name) = rest.split_once('/').ok_or_else(refused)?;
        if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\']) {
            return Err(refused());
        }
        let path = folder(Side::Incoming).join(checked(token)?).join(name);
        return path.exists().then_some(path).ok_or_else(refused);
    }
    if !paths::valid_id(id) {
        return Err("Unknown server.".into());
    }
    let real = fs::canonicalize(given).map_err(|_| refused())?;
    let home = fs::canonicalize(paths::server_dir(id)).map_err(|_| refused())?;
    real.starts_with(home).then_some(real).ok_or_else(refused)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_arrives_as_it_left() {
        let base = std::env::temp_dir().join(format!("mineshire-transfer-{}", std::process::id()));
        let world = base.join("world");
        fs::create_dir_all(world.join("region")).unwrap();
        let heavy: Vec<u8> = (0..PIECE * 3).map(|n| (n.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        fs::write(world.join("level.dat"), b"level").unwrap();
        fs::write(world.join("region").join("r.0.0.mca"), &heavy).unwrap();

        let packed = pack(&[world.to_string_lossy().into_owned()]).unwrap();
        assert_eq!(packed.names, ["world"]);
        let token = format!("{}-in", packed.token);
        let mut offset = 0;
        while offset < packed.size {
            let piece = read(&packed.token, offset).unwrap();
            write(&token, offset, &piece.data).unwrap();
            offset += piece.length;
        }
        unpack(&token, Some(packed.size)).unwrap();
        assert_eq!(size(&[world.to_string_lossy().into_owned()]), 5 + heavy.len() as u64);
        let landed = source("any", &format!("upload:{token}/world")).unwrap();
        assert_eq!(fs::read(landed.join("level.dat")).unwrap(), b"level");
        assert_eq!(fs::read(landed.join("region").join("r.0.0.mca")).unwrap(), heavy);

        discard(&packed.token).unwrap();
        discard(&token).unwrap();
        assert!(source("any", &format!("upload:{token}/world")).is_err());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_device_never_reads_files_it_was_not_sent() {
        for given in ["/etc/passwd", "upload:../x", "upload:abc/..", "upload:abc/../../secret", "upload:a.b/name"] {
            assert!(source("nobody-0000", given).is_err(), "{given}");
        }
    }

    #[test]
    fn pieces_may_arrive_in_any_order_but_never_short() {
        let token = fresh_token();
        write(&token, 5, "IHdvcmxk").unwrap();
        write(&token, 0, "aGVsbG8=").unwrap();
        assert_eq!(fs::read(archive(Side::Incoming, &token).unwrap()).unwrap(), b"hello world");
        assert!(unpack(&token, Some(99)).is_err());
        assert!(write("../escape", 0, "aGVsbG8=").is_err());
        assert!(write(&token, LARGEST + 1, "aGVsbG8=").is_err());
        discard(&token).unwrap();
    }
}
