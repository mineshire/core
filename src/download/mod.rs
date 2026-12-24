use futures_util::StreamExt;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;


mod checksum;
mod tracking;

pub use checksum::Checksum;

pub use tracking::{applying, busy_now, cancel_and_wait, protected, server_leaving, server_staying, wait_protected, working, Batch, Report, CANCELLED};
#[cfg(test)]
use tracking::{abort_all, busy, Counter};

const MAX_DOWNLOAD_BYTES: u64 = 4 * 1024 * 1024 * 1024;
use tracking::{aborted, partial, report, server_of, Update};
pub(crate) use tracking::target_gone;
#[cfg(test)]
use tracking::reset_abort;

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(concat!("Mineshire/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 10 {
                attempt.error("too many redirects")
            } else if attempt.url().scheme() != "https" {
                attempt.error("redirected to an insecure address")
            } else {
                attempt.follow()
            }
        }))
        .build()
        .map_err(|e| e.to_string())
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

pub async fn file_checked(label: &str, url: &str, dest: &Path, want: Option<&Checksum>, mut progress: impl FnMut(f64)) -> Result<(), String> {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let host = url.split('/').nth(2).unwrap_or(url).to_string();
    let server = server_of(dest);
    let say = |received: u64, total: u64, state: &str, error: Option<&str>| {
        report(Update { id, label, host: &host, received, total, state, error, server: server.as_deref(), unit: "bytes", group: None });
    };
    say(0, 0, "running", None);

    let result = fetch(url, dest, &host, want, |done, total| {
        say(done, total, "running", None);
        progress(if total == 0 { 0.0 } else { done as f64 / total as f64 });
    })
    .await;
    if result.is_err() {
        let _ = fs::remove_file(partial(dest));
    }

    match &result {
        Ok(size) => {
            say(*size, *size, "done", None);
            progress(1.0);
        }
        Err(error) if error == CANCELLED => say(0, 0, "cancelled", Some(error)),
        Err(error) => say(0, 0, "failed", Some(error)),
    }
    result.map(|_| ())
}

pub async fn text(url: &str) -> Result<String, String> {
    let response = client()?.get(url).send().await.map_err(|e| format!("Couldn’t reach {url}. ({e})"))?;
    if !response.status().is_success() {
        return Err(format!("{url} answered {}.", response.status()));
    }
    response.text().await.map_err(|e| e.to_string())
}

pub async fn tracked(label: &str, url: &str, dest: &Path, group: u64) -> Result<u64, String> {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let host = url.split('/').nth(2).unwrap_or(url).to_string();
    let server = server_of(dest);
    let say = |received: u64, state: &str, error: Option<&str>| {
        report(Update { id, label, host: &host, received, total: received, state, error, server: server.as_deref(), unit: "bytes", group: Some(group) });
    };
    say(0, "running", None);
    let result = fetch(url, dest, &host, None, |_, _| {}).await;
    if result.is_err() {
        let _ = fs::remove_file(partial(dest));
    }
    match &result {
        Ok(size) => say(*size, "done", None),
        Err(e) if e == CANCELLED => say(0, "cancelled", Some(e)),
        Err(e) => say(0, "failed", Some(e)),
    }
    result
}

pub async fn quiet(url: &str, dest: &Path) -> Result<u64, String> {
    let host = url.split('/').nth(2).unwrap_or(url).to_string();
    let result = fetch(url, dest, &host, None, |_, _| {}).await;
    if result.is_err() {
        let _ = fs::remove_file(partial(dest));
    }
    result
}

async fn fetch(url: &str, dest: &Path, host: &str, want: Option<&Checksum>, mut tick: impl FnMut(u64, u64)) -> Result<u64, String> {
    let _busy = working();
    if target_gone(dest) {
        return Err(CANCELLED.to_string());
    }
    if !url.starts_with("https://") {
        return Err(format!("Only secure (https) download links are allowed, and {host} isn’t one."));
    }
    if aborted() {
        return Err(CANCELLED.to_string());
    }
    let response = client()?
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Couldn’t reach {host}. Check your internet connection. ({e})"))?;

    if !response.status().is_success() {
        return Err(format!("{host} answered {} when downloading the file.", response.status()));
    }

    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let part = partial(dest);
    let total = response.content_length().unwrap_or(0);
    let _ = fs::remove_file(&part);
    let mut out = tokio::fs::File::create_new(&part).await.map_err(|e| e.to_string())?;
    let mut stream = response.bytes_stream();
    let (mut done, mut last) = (0u64, Instant::now());
    let mut hasher = want.map(|w| w.hasher());

    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| format!("The download from {host} was interrupted. ({e})"))?;
        out.write_all(&chunk).await.map_err(|e| e.to_string())?;
        if let Some(h) = hasher.as_mut() {
            h.update(&chunk);
        }
        done += chunk.len() as u64;
        if done > MAX_DOWNLOAD_BYTES {
            drop(out);
            let _ = fs::remove_file(&part);
            return Err(format!("The file from {host} is larger than 4 GB, so the download was stopped."));
        }
        if last.elapsed() > Duration::from_millis(120) {
            last = Instant::now();
            if target_gone(dest) || aborted() {
                return Err(CANCELLED.to_string());
            }
            tick(done, total);
        }
    }
    out.flush().await.map_err(|e| e.to_string())?;
    drop(out);
    if let (Some(h), Some(w)) = (hasher, want) {
        if !h.matches(w) {
            let _ = fs::remove_file(&part);
            return Err(format!("The file from {host} doesn’t match its published checksum, so it was thrown away. Try again; if it keeps happening, the download may have been tampered with."));
        }
    }
    fs::rename(&part, dest).map_err(|e| e.to_string())?;
    Ok(done)
}

const MAX_ENTRIES: usize = 1_000_000;
const MAX_UNPACKED: u64 = 50 * 1024 * 1024 * 1024;

pub fn vet_zip(zip: &mut zip::ZipArchive<fs::File>) -> Result<(), String> {
    if zip.len() > MAX_ENTRIES {
        return Err("This zip file holds too many files to unpack.".into());
    }
    let mut total = 0u64;
    for i in 0..zip.len() {
        let entry = zip.by_index(i).map_err(|e| format!("Couldn’t unpack the download. ({e})"))?;
        if entry.is_symlink() {
            return Err("This zip file contains a shortcut (a symbolic link), so Mineshire won’t unpack it.".into());
        }
        total = total.saturating_add(entry.size());
        if total > MAX_UNPACKED {
            return Err("This zip file would unpack to more than 50 GB, so Mineshire won’t open it.".into());
        }
    }
    Ok(())
}

pub fn copy_entry(entry: &mut zip::read::ZipFile<'_, fs::File>, out: &mut fs::File) -> std::io::Result<u64> {
    use std::io::Read;
    let declared = entry.size();
    let copied = std::io::copy(&mut entry.take(declared.saturating_add(1)), out)?;
    if copied != declared {
        return Err(std::io::Error::other("a file inside isn’t the size the zip says it is"));
    }
    Ok(copied)
}

fn extract(zip: &mut zip::ZipArchive<fs::File>, into: &Path) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("Couldn’t unpack the download. ({e})");
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).map_err(|e| format!("Couldn’t unpack the download. ({e})"))?;
        let relative = entry.enclosed_name().ok_or("This zip file holds a file with an unsafe path, so Mineshire won’t unpack it.")?;
        let target = into.join(relative);
        crate::paths::stays_inside(into, &target)?;
        if entry.is_dir() {
            fs::create_dir_all(&target).map_err(fail)?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(fail)?;
        }
        if fs::symlink_metadata(&target).is_ok_and(|m| !m.is_file()) {
            fs::remove_file(&target).map_err(fail)?;
        }
        let mut out = fs::File::create(&target).map_err(fail)?;
        copy_entry(&mut entry, &mut out).map_err(fail)?;
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            out.set_permissions(fs::Permissions::from_mode(mode & 0o777)).map_err(fail)?;
        }
    }
    Ok(())
}

pub fn unpack(archive: &Path, into: &Path) -> Result<(), String> {
    fs::create_dir_all(into).map_err(|e| e.to_string())?;
    let name = archive.to_string_lossy().to_lowercase();
    let opened = fs::File::open(archive).map_err(|e| e.to_string())?;

    if name.ends_with(".zip") {
        let mut zip = zip::ZipArchive::new(opened).map_err(|e| format!("The download isn’t a valid zip file. ({e})"))?;
        vet_zip(&mut zip)?;
        extract(&mut zip, into)
    } else {
        let decoder = flate2::read::GzDecoder::new(opened);
        tar::Archive::new(decoder)
            .unpack(into)
            .map_err(|e| format!("Couldn’t unpack the download. ({e})"))
    }
}

#[cfg(test)]
mod tests;
