use super::*;
use crate::paths;

#[test]
fn a_server_being_deleted_gets_nothing_written_and_its_folder_is_not_remade() {
    let id = "zz-deleted-test";
    let dest = paths::server_dir(id).join("mods").join("a.jar");
    server_leaving(id);
    let result = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(fetch("http://127.0.0.1:9/a.jar", &dest, "test", None, |_, _| {}));
    server_staying(id);
    assert_eq!(result.unwrap_err(), CANCELLED);
    assert!(!paths::server_dir(id).exists());
}

#[test]
fn plain_http_links_are_refused() {
    let dir = paths::server_dir("zz-http-test");
    std::fs::create_dir_all(&dir).unwrap();
    let result = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(fetch("http://example.com/a.jar", &dir.join("a.jar"), "example.com", None, |_, _| {}));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(result.unwrap_err().contains("https"));
}

#[test]
fn a_counter_counts_guards_and_forgets_them_on_drop() {
    let counter = Counter::new();
    assert_eq!(counter.count(), 0);
    let first = counter.enter();
    assert_eq!(counter.count(), 1);
    let second = counter.enter();
    assert_eq!(counter.count(), 2);
    drop(first);
    drop(second);
    assert_eq!(counter.count(), 0);
}

#[test]
fn work_is_busy_only_while_a_guard_is_held() {
    let counter = Counter::new();
    assert!(!busy(&counter));
    let guard = counter.enter();
    assert!(busy(&counter));
    drop(guard);
    assert!(!busy(&counter));
}

struct ResetAbort;

impl Drop for ResetAbort {
    fn drop(&mut self) {
        reset_abort();
    }
}

#[test]
fn an_aborted_fetch_is_cancelled_and_leaves_no_part_file() {
    let dir = paths::server_dir("zz-abort-test");
    std::fs::create_dir_all(&dir).unwrap();
    let dest = dir.join("a.jar");
    let _reset = ResetAbort;
    abort_all();
    let result = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(fetch("https://127.0.0.1:9/a.jar", &dest, "test", None, |_, _| {}));
    let part_left = partial(&dest).exists();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(result.unwrap_err(), CANCELLED);
    assert!(!part_left);
}

#[test]
fn a_folder_that_is_already_gone_stops_the_download_too() {
    let dest = paths::server_dir("zz-never-existed").join("a.jar");
    let result = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(fetch("http://127.0.0.1:9/a.jar", &dest, "test", None, |_, _| {}));
    assert_eq!(result.unwrap_err(), CANCELLED);
}
