use std::fs;
use std::path::{Path, PathBuf};

use super::{download, java_system, meta, paths};

const EXE: &str = if cfg!(windows) { "java.exe" } else { "java" };

const OS: &str = if cfg!(windows) {
    "windows"
} else if cfg!(target_os = "macos") {
    "mac"
} else {
    "linux"
};

const COMPILER: &str = if cfg!(windows) { "javac.exe" } else { "javac" };

const ARCH: &str = if cfg!(target_arch = "aarch64") { "aarch64" } else { "x64" };

fn find(dir: &Path, depth: u32) -> Option<PathBuf> {
    let direct = dir.join("bin").join(EXE);
    if direct.is_file() {
        return Some(direct);
    }
    if depth == 0 {
        return None;
    }
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.path().is_dir())
        .find_map(|e| find(&e.path(), depth - 1))
}

pub fn installed(major: u32) -> Option<PathBuf> {
    find(&paths::java_dir(major), 4)
}

fn has_compiler(java: &Path) -> bool {
    java.with_file_name(COMPILER).is_file()
}

static DOWNLOADING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(serde::Deserialize)]
struct Package {
    link: String,
    checksum: String,
}

#[derive(serde::Deserialize)]
struct Binary {
    package: Package,
}

#[derive(serde::Deserialize)]
struct Asset {
    binary: Binary,
}

async fn latest_package(major: u32, jdk: bool) -> Result<(String, download::Checksum), String> {
    let image = if jdk { "jdk" } else { "jre" };
    let url = format!(
        "https://api.adoptium.net/v3/assets/latest/{major}/hotspot?architecture={ARCH}&image_type={image}&os={OS}&vendor=eclipse"
    );
    let text = download::text(&url).await.map_err(|e| format!("Couldn’t look up Java {major}. {e}"))?;
    let assets: Vec<Asset> = serde_json::from_str(&text).map_err(|_| format!("Adoptium answered about Java {major} in a way Mineshire doesn’t understand."))?;
    let package = assets.into_iter().next().ok_or_else(|| format!("Adoptium has no Java {major} for this computer."))?.binary.package;
    let want = download::Checksum::parse(&package.checksum).ok_or_else(|| format!("Adoptium gave no usable checksum for Java {major}."))?;
    Ok((package.link, want))
}

pub async fn ensure(major: u32, progress: impl FnMut(f64)) -> Result<PathBuf, String> {
    ensure_kit(major, false, progress).await
}

pub struct Picked {
    pub path: PathBuf,
    pub provided: bool,
}

pub async fn pick(major: u32, jdk: bool, keep_provided: bool, progress: impl FnMut(f64)) -> Result<Picked, String> {
    if !keep_provided {
        if let Some(path) = on_computer(major, jdk).await {
            return Ok(Picked { path, provided: false });
        }
    }
    let path = ensure_kit(major, jdk, progress).await?;
    Ok(Picked { path, provided: true })
}

async fn on_computer(major: u32, jdk: bool) -> Option<PathBuf> {
    crate::rt::spawn_blocking(move || java_system::find(major, jdk)).await.ok().flatten()
}

pub async fn for_server(id: &str, major: u32) -> Result<PathBuf, String> {
    let kept = meta::read(id)?.provided_java == Some(major);
    let picked = pick(major, false, kept, |_| {}).await?;
    if picked.provided && !kept {
        let _turn = meta::turn();
        let mut server = meta::read(id)?;
        server.provided_java = Some(major);
        meta::write(&server)?;
    }
    Ok(picked.path)
}

#[derive(serde::Serialize)]
pub struct ServerJava {
    pub major: u32,
    pub provided: bool,
}

pub async fn of_server(id: &str) -> Result<Option<ServerJava>, String> {
    let server = meta::read(id)?;
    let Some(major) = server.java_major else { return Ok(None) };
    let provided = server.provided_java == Some(major) || on_computer(major, false).await.is_none();
    Ok(Some(ServerJava { major, provided }))
}

async fn ensure_kit(major: u32, jdk: bool, progress: impl FnMut(f64)) -> Result<PathBuf, String> {
    let ready = |path: &PathBuf| !jdk || has_compiler(path);
    if let Some(path) = installed(major).filter(ready) {
        return Ok(path);
    }
    let _only_one = DOWNLOADING.lock().await;
    if let Some(path) = installed(major).filter(ready) {
        return Ok(path);
    }

    let (url, want) = latest_package(major, jdk).await?;
    let ext = if cfg!(windows) { "zip" } else { "tar.gz" };
    let archive = paths::cache_dir().join(format!("java-{major}.{ext}"));
    let target = paths::java_dir(major);
    let staging = target.with_extension("unpacking");

    download::file_checked(&format!("Java {major}"), &url, &archive, Some(&want), progress)
        .await
        .map_err(|e| format!("Couldn’t download Java {major}. {e}"))?;

    let _ = fs::remove_dir_all(&staging);
    let unpack = {
        let (archive, staging) = (archive.clone(), staging.clone());
        crate::rt::spawn_blocking(move || download::unpack(&archive, &staging))
    };
    unpack.await.map_err(|e| e.to_string())??;

    let old = target.with_extension("old");
    let _ = fs::remove_dir_all(&old);
    if target.exists() {
        fs::rename(&target, &old).map_err(|e| format!("Couldn’t replace Java {major}. A server using it may still be running. ({e})"))?;
    }
    fs::rename(&staging, &target).map_err(|e| format!("Couldn’t put Java {major} in place. ({e})"))?;
    let _ = fs::remove_dir_all(&old);
    let _ = fs::remove_file(&archive);

    installed(major).ok_or_else(|| format!("Java {major} was downloaded but its program wasn’t found."))
}

#[derive(serde::Serialize)]
pub struct Runtime {
    pub major: u32,
    pub size: u64,
}

fn size_of(dir: &Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        for entry in fs::read_dir(&next).into_iter().flatten().flatten() {
            match entry.metadata() {
                Ok(m) if m.is_dir() => stack.push(entry.path()),
                Ok(m) => total += m.len(),
                Err(_) => {}
            }
        }
    }
    total
}

pub fn list() -> Vec<Runtime> {
    let mut out: Vec<Runtime> = fs::read_dir(paths::root().join("java"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let major: u32 = e.file_name().to_string_lossy().parse().ok()?;
            installed(major).map(|_| Runtime { major, size: size_of(&e.path()) })
        })
        .collect();
    out.sort_by_key(|r| r.major);
    out
}

pub fn remove(major: u32) -> Result<(), String> {
    let dir = paths::java_dir(major);
    if !dir.exists() {
        return Ok(());
    }
    fs::remove_dir_all(&dir).map_err(|e| format!("Couldn’t remove Java {major}. A server using it may still be running. ({e})"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_runtime_without_javac_is_not_a_jdk() {
        let dir = std::env::temp_dir().join(format!("mineshire-java-test-{}", std::process::id()));
        let bin = dir.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let java = bin.join(EXE);
        fs::write(&java, b"").unwrap();
        assert!(!has_compiler(&java));
        fs::write(bin.join(COMPILER), b"").unwrap();
        assert!(has_compiler(&java));
        let _ = fs::remove_dir_all(&dir);
    }
}
