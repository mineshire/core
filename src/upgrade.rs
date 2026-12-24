use std::cmp::Ordering;
use std::path::Path;

use crate::host::Host;

use super::{install, meta, paths};

pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let (a_nums, a_rank, a_build) = split(a);
    let (b_nums, b_rank, b_build) = split(b);
    for i in 0..a_nums.len().max(b_nums.len()) {
        let ord = a_nums.get(i).copied().unwrap_or(0).cmp(&b_nums.get(i).copied().unwrap_or(0));
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a_rank.cmp(&b_rank).then(a_build.cmp(&b_build))
}

fn split(id: &str) -> (Vec<u64>, u8, u64) {
    let mut parts = id.splitn(2, '-');
    let base = parts.next().unwrap_or("");
    let suffix = parts.next().unwrap_or("");
    let nums = base.split('.').map(|n| n.parse().unwrap_or(0)).collect();
    let lower = suffix.to_lowercase();
    let rank = if suffix.is_empty() {
        3
    } else if lower.starts_with("rc") {
        2
    } else if lower.starts_with("pre") {
        1
    } else {
        0
    };
    let build = suffix
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse()
        .unwrap_or(0);
    (nums, rank, build)
}

const KEPT: [&str; 3] = ["server.properties", "allowlist.json", "permissions.json"];

fn check_direction(current: &str, target: &str, older: bool) -> Result<(), String> {
    if current == target {
        return Err(format!("This server already runs {current}."));
    }
    if older {
        return Ok(());
    }
    match compare_versions(current, target) {
        Ordering::Less => Ok(()),
        Ordering::Equal => Err(format!("This server already runs {current}.")),
        Ordering::Greater => {
            Err("Going back to an older version isn’t supported, because the world may already use newer blocks.".into())
        }
    }
}

fn keep(dir: &Path) -> Vec<(String, Vec<u8>)> {
    KEPT.iter()
        .filter_map(|name| crate::paths::read_own(&dir.join(name)).ok().map(|bytes| (name.to_string(), bytes)))
        .collect()
}

fn restore(dir: &Path, kept: &[(String, Vec<u8>)]) {
    for (name, bytes) in kept {
        let _ = crate::paths::replace_file(&dir.join(name), bytes);
    }
}

pub async fn run(
    app: &Host,
    id: String,
    version: String,
    java_major: Option<u32>,
    launch: meta::Launch,
    steps: Vec<install::Step>,
    running: bool,
    older: bool,
) -> Result<(), String> {
    apply(app, Job { id, version, java_major, launch, steps, running }, Gate::Change { older }).await
}

pub async fn run_repair(
    app: &Host,
    id: String,
    version: String,
    java_major: Option<u32>,
    launch: meta::Launch,
    steps: Vec<install::Step>,
    running: bool,
) -> Result<(), String> {
    apply(app, Job { id, version, java_major, launch, steps, running }, Gate::Same).await
}

enum Gate {
    Change { older: bool },
    Same,
}

struct Job {
    id: String,
    version: String,
    java_major: Option<u32>,
    launch: meta::Launch,
    steps: Vec<install::Step>,
    running: bool,
}

async fn apply(app: &Host, job: Job, gate: Gate) -> Result<(), String> {
    let _busy = super::download::working();
    let Job { id, version, java_major, launch, steps, running } = job;
    if !paths::valid_id(&id) {
        return Err("Unknown server.".into());
    }
    let version = version.trim().to_string();
    if version.is_empty() || version.len() > 32 {
        return Err("That version doesn’t look right.".into());
    }
    if let Some(major) = java_major {
        if !(8..=99).contains(&major) {
            return Err("That isn’t a Java version.".into());
        }
    }
    if steps.is_empty() {
        return Err("There is nothing to download for that version.".into());
    }
    let meta = meta::read(&id)?;
    if meta.modpack.is_some() {
        return Err("This server was made from a modpack, so its version follows the pack.".into());
    }
    if running {
        return Err(match gate {
            Gate::Change { .. } => "Stop the server before changing its version.".into(),
            Gate::Same => "Stop the server before repairing it.".into(),
        });
    }
    match gate {
        Gate::Change { older } => check_direction(&meta.version, &version, older)?,
        Gate::Same => {
            if meta.version != version {
                return Err("Repair keeps the version the server already runs. To change it, use Change version instead.".into())
            }
        }
    }
    let dir = paths::server_dir(&id);
    if !dir.is_dir() {
        return Err("That server no longer exists.".into());
    }

    let _kept = crate::runtime::reserve(&id)?;
    let kept = keep(&dir);
    let keep_provided = java_major.is_some() && meta.provided_java == java_major;
    let result = install::apply_steps(app, &id, &dir, java_major, keep_provided, &steps).await;
    restore(&dir, &kept);
    let provided = result?;

    let meta = {
        let _turn = meta::turn();
        let mut meta = meta::read(&id)?;
        meta.version = version;
        meta.java_major = java_major;
        meta.provided_java = java_major.filter(|_| provided);
        meta.launch = launch;
        meta::write(&meta)?;
        meta
    };
    let _ = crate::rt::spawn_blocking(crate::items::prune).await;
    crate::items::prepare(&meta.edition, &meta.version);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{install, meta};
    use std::cmp::Ordering::*;

    #[test]
    fn newer_versions_compare_higher() {
        assert_eq!(compare_versions("1.21.4", "26.1"), Less);
        assert_eq!(compare_versions("26.1", "26.2"), Less);
        assert_eq!(compare_versions("1.21.4", "1.21.4"), Equal);
        assert_eq!(compare_versions("26.2", "26.1"), Greater);
        assert_eq!(compare_versions("1.21-rc1", "1.21"), Less);
        assert_eq!(compare_versions("1.21-pre3", "1.21-rc1"), Less);
        assert_eq!(compare_versions("1.20.1", "1.21"), Less);
    }

    #[test]
    fn only_newer_versions_pass_the_gate() {
        assert!(check_direction("1.21.4", "26.1", false).is_ok());
        assert!(check_direction("1.21.4", "1.21.4", false).is_err());
        assert!(check_direction("26.1", "1.21.4", false).is_err());
    }

    #[test]
    fn older_versions_pass_only_when_asked() {
        assert!(check_direction("26.4", "26.3", true).is_ok());
        assert!(check_direction("26.4", "26.4", true).is_err());
    }

    #[test]
    fn frontend_plan_shapes_deserialize() {
        let step: install::Step = serde_json::from_str(
            r#"{"kind":"download","url":"https://example.com/server.jar","file":"server.jar","label":"Downloading Paper 26.1","sha256":"ab12"}"#,
        )
        .expect("download step");
        assert!(matches!(step, install::Step::Download { .. }));

        let step: install::Step =
            serde_json::from_str(r#"{"kind":"java","args":["-jar","BuildTools.jar","--rev","1.21.4"],"label":"Building Spigot 1.21.4"}"#)
                .expect("java step");
        assert!(matches!(step, install::Step::Java { .. }));

        let step: install::Step =
            serde_json::from_str(r#"{"kind":"unzip","file":"bedrock-server.zip","label":"Unpacking the server"}"#)
                .expect("unzip step");
        assert!(matches!(step, install::Step::Unzip { .. }));

        let launch: meta::Launch =
            serde_json::from_str(r#"{"kind":"java","args":["-jar","server.jar","nogui"]}"#).expect("java launch");
        assert!(matches!(launch, meta::Launch::Java { .. }));

        let launch: meta::Launch = serde_json::from_str(r#"{"kind":"native","exe":"bedrock_server"}"#).expect("native launch");
        assert!(matches!(launch, meta::Launch::Native { .. }));
    }

    #[test]
    fn kept_files_are_put_back() {
        let dir = std::env::temp_dir().join("mineshire-upgrade-kept-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("server.properties"), "server-port=25566\n").unwrap();
        std::fs::write(dir.join("allowlist.json"), "[{\"name\":\"Herobrine\"}]").unwrap();

        let kept = keep(&dir);
        assert_eq!(kept.len(), 2);
        std::fs::write(dir.join("server.properties"), "server-port=19132\n").unwrap();
        std::fs::write(dir.join("allowlist.json"), "[]").unwrap();
        std::fs::remove_file(dir.join("server.properties")).unwrap();
        restore(&dir, &kept);

        assert_eq!(std::fs::read_to_string(dir.join("server.properties")).unwrap(), "server-port=25566\n");
        assert_eq!(std::fs::read_to_string(dir.join("allowlist.json")).unwrap(), "[{\"name\":\"Herobrine\"}]");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
