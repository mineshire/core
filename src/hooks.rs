use std::sync::OnceLock;

type AfterBackup = Box<dyn Fn(String, String, bool) + Send + Sync>;

static AFTER_BACKUP: OnceLock<AfterBackup> = OnceLock::new();

pub fn on_backup_made(hook: impl Fn(String, String, bool) + Send + Sync + 'static) {
    let _ = AFTER_BACKUP.set(Box::new(hook));
}

pub fn backup_made(server_id: String, file: String, deferred: bool) {
    if let Some(hook) = AFTER_BACKUP.get() {
        hook(server_id, file, deferred);
    }
}

type ServerDeleted = Box<dyn Fn(String) + Send + Sync>;

static SERVER_DELETED: OnceLock<ServerDeleted> = OnceLock::new();

pub fn on_server_deleted(hook: impl Fn(String) + Send + Sync + 'static) {
    let _ = SERVER_DELETED.set(Box::new(hook));
}

pub fn server_deleted(server_id: String) {
    if let Some(hook) = SERVER_DELETED.get() {
        hook(server_id);
    }
}
