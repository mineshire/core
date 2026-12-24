pub mod dropbox;
pub mod dropbox_files;
pub mod fetch;
mod kind;
pub mod onedrive;
pub mod onedrive_files;
mod remote;
pub mod source;
pub mod upload;

use serde_json::json;
use std::collections::HashSet;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Mutex, OnceLock};

use super::{backups, drive_queue, events, meta};
pub use kind::Cloud;
pub use remote::{beyond, Remote};

pub type Pending<'a, T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send + 'a>>;

pub enum Door {
    Link(String),
    Dropbox(dropbox::Access),
    OneDrive(String),
}

pub trait Target: Send + Sync + 'static {
    fn ready(&self, cloud: Cloud) -> bool;
    fn client(&self) -> Result<reqwest::Client, String>;
    fn open<'a>(&'a self, cloud: Cloud, server_id: &'a str, name: &'a str, file: &'a str) -> Pending<'a, Option<Door>>;
    fn sent<'a>(&'a self, cloud: Cloud, server_id: &'a str, keep: Option<u32>, id: &'a str) -> Pending<'a, ()>;
}

static TARGET: OnceLock<Box<dyn Target>> = OnceLock::new();
static BUSY: Mutex<Option<HashSet<String>>> = Mutex::new(None);
static LINE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub fn init(target: impl Target) {
    let _ = TARGET.set(Box::new(target));
}

pub fn ready(cloud: Cloud) -> bool {
    TARGET.get().is_some_and(|target| target.ready(cloud))
}

fn held() -> std::sync::MutexGuard<'static, Option<HashSet<String>>> {
    BUSY.lock().unwrap_or_else(|p| p.into_inner())
}

pub fn busy(key: &str) -> bool {
    held().as_ref().is_some_and(|set| set.contains(key))
}

pub fn sending(server_id: &str) -> bool {
    held().as_ref().is_some_and(|set| set.iter().any(|key| key.split('/').next() == Some(server_id)))
}

pub fn any_busy() -> bool {
    held().as_ref().is_some_and(|set| !set.is_empty())
}

pub struct Hold(String);

impl Drop for Hold {
    fn drop(&mut self) {
        if let Some(set) = held().as_mut() {
            set.remove(&self.0);
        }
    }
}

pub fn hold(key: &str) -> Option<Hold> {
    held().get_or_insert_with(HashSet::new).insert(key.to_string()).then(|| Hold(key.to_string()))
}

fn progress(cloud: Cloud, server_id: &str, file: &str, fraction: f64) {
    events::emit("drive://progress", &json!({ "serverId": server_id, "file": file, "kind": "upload", "fraction": fraction, "cloud": cloud }));
}

pub fn done(cloud: Cloud, server_id: &str, file: &str, error: Option<&str>) {
    events::emit("drive://done", &json!({ "serverId": server_id, "file": file, "ok": error.is_none(), "error": error, "cloud": cloud }));
}

async fn deliver(cloud: Cloud, server_id: &str, file: &str, total: Option<u64>, pieces: source::Pieces, told: impl Fn(u64)) -> Result<Option<u64>, String> {
    let target = TARGET.get().ok_or_else(|| format!("{} isn’t connected.", cloud.name()))?;
    let _turn = LINE.lock().await;
    let server = meta::read(server_id)?;
    let Some(door) = target.open(cloud, server_id, &server.name, file).await? else { return Ok(None) };
    let client = target.client()?;
    let sent = match door {
        Door::Link(url) => upload::send(&client, &url, pieces, told).await?,
        Door::Dropbox(access) => dropbox::send(&client, dropbox::CONTENT, &access, &dropbox::path_of(server_id, file), pieces, told).await?,
        Door::OneDrive(url) => {
            let total = total.ok_or("OneDrive needs the backup’s size before it starts. Try again.")?;
            onedrive::send(&client, &url, &dropbox::path_of(server_id, file), total, pieces, told).await?
        }
    };
    let _ = target.sent(cloud, server_id, server.backup_keep, &sent.id).await;
    Ok(Some(sent.size))
}

pub async fn send_folder(cloud: Cloud, server_id: &str, file: &str, folder: PathBuf, files: Vec<PathBuf>) -> Result<u64, String> {
    progress(cloud, server_id, file, 0.0);
    let (id, name) = (server_id.to_string(), file.to_string());
    let pieces = source::zipped(folder, files, move |fraction| {
        progress(cloud, &id, &name, fraction);
        events::emit("backup://progress", &json!({ "serverId": id, "fraction": fraction }));
    });
    deliver(cloud, server_id, file, None, pieces, |_| {}).await?.ok_or_else(|| format!("A backup with that name is already in {}.", cloud.name()))
}

async fn upload_local(cloud: Cloud, server_id: &str, file: &str) -> Result<(), String> {
    let path = backups::resolve(server_id, file)?;
    let size = std::fs::metadata(&path).map_err(|_| "That backup doesn’t exist.".to_string())?.len();
    if size == 0 {
        return Err("That backup is empty, so it wasn’t sent.".into());
    }
    progress(cloud, server_id, file, 0.0);
    deliver(cloud, server_id, file, Some(size), source::file(path), |bytes| progress(cloud, server_id, file, bytes as f64 / size as f64)).await?;
    Ok(())
}

pub async fn send_file(cloud: Cloud, server_id: &str, file: &str, delete_after: bool) -> Result<(), String> {
    let _hold = hold(&format!("{server_id}/{file}")).ok_or("That backup is already being sent.")?;
    let outcome = upload_local(cloud, server_id, file).await.and_then(|()| {
        drive_queue::done(server_id, file)?;
        if delete_after {
            let _ = backups::delete(server_id, file);
        }
        Ok(())
    });
    done(cloud, server_id, file, outcome.as_ref().err().map(String::as_str));
    outcome
}

pub async fn drain() -> Result<(), String> {
    let mut outcome = Ok(());
    for (server_id, file) in drive_queue::waiting() {
        let cloud = drive_queue::cloud(&server_id);
        if !ready(cloud) || busy(&format!("{server_id}/{file}")) {
            continue;
        }
        if let Err(error) = send_file(cloud, &server_id, &file, false).await {
            outcome = Err(error);
        }
    }
    outcome
}
