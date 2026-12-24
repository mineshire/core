use std::fs;
use std::path::Path;

use super::super::paths;

pub const REFUSED: &str = "Launch files, programs, libraries and restart scripts can’t be changed this way, because that would let someone run code on this computer. Change it by hand if you really need to.";
const PROGRAM_ENDINGS: [&str; 12] = [".jar", ".sh", ".bat", ".cmd", ".ps1", ".exe", ".dll", ".so", ".dylib", ".command", ".desktop", ".lnk"];
const LAUNCH_FILES: [&str; 3] = ["user_jvm_args.txt", "fabric-server-launcher.properties", "quilt-server-launcher.properties"];
const RESTART_FILES: [&str; 2] = ["spigot.yml", "paper-global.yml"];
const RESTART_KEY: &str = "restart-script";

fn parts(path: &str) -> Vec<String> {
    path.replace('\\', "/")
        .to_lowercase()
        .split('/')
        .map(|part| part.split(':').next().unwrap_or(part).trim_end_matches(['.', ' ']).to_string())
        .filter(|part| !part.is_empty())
        .collect()
}

pub fn starts_programs(path: &str) -> bool {
    parts(path).iter().any(|part| {
        part == "libraries" || LAUNCH_FILES.contains(&part.as_str()) || part.ends_with("_args.txt") || PROGRAM_ENDINGS.iter().any(|end| part.ends_with(end))
    })
}

pub fn holds_restart_script(path: &str) -> bool {
    parts(path).last().is_some_and(|name| RESTART_FILES.contains(&name.as_str()))
}

fn in_addon_folder(path: &str) -> bool {
    let parts = parts(path);
    matches!(parts.first().map(String::as_str), Some("plugins" | "mods")) || parts.get(1).is_some_and(|part| part == "datapacks")
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

fn changes_restart_script(old: &str, new: &str) -> bool {
    let known: Vec<&str> = old.lines().map(str::trim).collect();
    let lines: Vec<&str> = new.lines().filter(|line| !line.trim().is_empty()).collect();
    lines.iter().enumerate().any(|(n, line)| {
        let named = line.contains(RESTART_KEY);
        let continued = named && lines.get(n + 1).is_some_and(|next| indent(next) > indent(line));
        continued || ((named || line.contains('\\')) && !known.contains(&line.trim()))
    })
}

pub fn check_write(id: &str, relative: &str, content: &str) -> Result<(), String> {
    if starts_programs(relative) {
        return Err(REFUSED.into());
    }
    if holds_restart_script(relative) {
        let old = super::resolve(id, relative)?.canonicalize().ok().and_then(|real| crate::paths::read_own_text(&real)).unwrap_or_default();
        if changes_restart_script(&old, content) {
            return Err(REFUSED.into());
        }
    }
    Ok(())
}

pub fn check_import(folder: &str, source: &Path) -> Result<(), String> {
    let name = source.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let relative = if folder.is_empty() { name } else { format!("{folder}/{name}") };
    if in_addon_folder(&relative) {
        return Ok(());
    }
    if starts_programs(&relative) {
        return Err(REFUSED.into());
    }
    if source.is_dir() {
        for entry in fs::read_dir(source).map_err(|e| e.to_string())?.flatten() {
            check_import(&relative, &entry.path())?;
        }
    } else if holds_restart_script(&relative) {
        let text = String::from_utf8_lossy(&paths::read_own(source)?).into_owned();
        if changes_restart_script("", &text) {
            return Err(REFUSED.into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = "settings:\n  restart-script: ./start.sh\n  save-user-cache: false\n";

    #[test]
    fn launch_files_and_programs_are_recognised_however_they_are_spelled() {
        for path in ["libraries/a/unix_args.txt", "Libraries/x.txt", "user_jvm_args.txt", "./USER_JVM_ARGS.TXT", "user_jvm_args.txt.", "a\\win_args.txt", "run.sh", "start.BAT", "plugins/x.jar", "mods/y.JAR", "x.ps1:stream", "fabric-server-launcher.properties"] {
            assert!(starts_programs(path), "{path}");
        }
    }

    #[test]
    fn ordinary_files_are_left_alone() {
        for path in ["server.properties", "ops.json", "plugins/Essentials/config.yml", "world/level.dat", "logs/latest.log", "mods/readme.txt", "librariesnotes.txt", "spigot.yml"] {
            assert!(!starts_programs(path), "{path}");
        }
    }

    #[test]
    fn other_settings_beside_the_restart_script_can_change() {
        assert!(!changes_restart_script(OLD, "settings:\n  restart-script: ./start.sh\n  save-user-cache: true\n"));
        assert!(!changes_restart_script(OLD, "settings:\n  save-user-cache: true\n"));
    }

    #[test]
    fn a_new_restart_script_is_noticed_however_it_is_written() {
        for text in [
            "settings:\n  restart-script: notes.txt\n",
            "settings: {restart-script: notes.txt}\n",
            "settings:\n  \"restart\\u002dscript\": notes.txt\n",
            "settings:\n  \"restart-\\\n    script\": notes.txt\n",
            "settings:\n  ? restart-script\n  : notes.txt\n",
            "settings:\n  restart-script: ./start.sh\n    more\n",
            "a: 1\rsettings: {restart-script: notes.txt}\n",
        ] {
            assert!(changes_restart_script(OLD, text), "{text}");
        }
    }
}
