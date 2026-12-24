use serde::Serialize;
use std::fs;
use std::path::PathBuf;

use super::paths;

const CONFIG: &str = "plugins/Geyser-Spigot/config.yml";
const DEFAULT_PORT: u16 = 19132;

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct GeyserInfo {
    pub installed: bool,
    pub config_ready: bool,
    pub port: u16,
}

fn config_path(id: &str) -> PathBuf {
    paths::server_dir(id).join(CONFIG)
}

fn has_jar(id: &str) -> bool {
    let Ok(entries) = fs::read_dir(paths::server_dir(id).join("plugins")) else { return false };
    entries.flatten().any(|e| {
        let name = e.file_name().to_string_lossy().to_lowercase();
        name.ends_with(".jar") && name.contains("geyser")
    })
}

fn read_port(text: &str) -> Option<u16> {
    let mut inside = false;
    for line in text.lines() {
        let content = line.split('#').next().unwrap_or("").trim_end();
        if content.trim().is_empty() {
            continue;
        }
        if !content.starts_with([' ', '\t']) {
            inside = content.trim() == "bedrock:";
            continue;
        }
        if inside {
            if let Some(value) = content.trim().strip_prefix("port:") {
                return value.trim().trim_matches(['"', '\'']).parse::<u16>().ok().filter(|p| *p >= 1024);
            }
        }
    }
    None
}

const SKIP_PACKS: [(&str, &str); 2] = [("force-resource-packs", "false"), ("enable-integrated-pack", "false")];

fn set_values(text: &str, wanted: &[(&str, &str)]) -> (String, bool) {
    let mut changed = false;
    let out: String = text
        .split_inclusive('\n')
        .map(|line| {
            let body = line.trim_end_matches(['\r', '\n']);
            let ending = &line[body.len()..];
            let trimmed = body.trim_start();
            for (key, value) in wanted {
                let Some(rest) = trimmed.strip_prefix(&format!("{key}:")) else { continue };
                if rest.split('#').next().unwrap_or("").trim() == *value {
                    return line.to_string();
                }
                changed = true;
                let indent = &body[..body.len() - trimmed.len()];
                return format!("{indent}{key}: {value}{ending}");
            }
            line.to_string()
        })
        .collect();
    (out, changed)
}

pub fn skip_packs(id: &str) -> Result<bool, String> {
    let path = config_path(id);
    let Some(text) = crate::paths::read_own_text(&path) else { return Ok(false) };
    let (next, changed) = set_values(&text, &SKIP_PACKS);
    if changed {
        crate::paths::replace_file(&path, next.as_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(changed)
}

pub fn info(id: &str) -> GeyserInfo {
    let text = crate::paths::read_own_text(&config_path(id));
    GeyserInfo {
        installed: has_jar(id),
        config_ready: text.is_some(),
        port: text.as_deref().and_then(read_port).unwrap_or(DEFAULT_PORT),
    }
}

#[cfg(test)]
mod tests {
    use super::{read_port, set_values};

    const OFF: [(&str, &str); 2] = [("force-resource-packs", "false"), ("enable-integrated-pack", "false")];

    #[test]
    fn turns_the_pack_settings_off_and_keeps_the_rest() {
        let text = "a: 1\r\n  # note\r\n  force-resource-packs: true # why\r\n  enable-integrated-pack: true\r\nb: 2\r\n";
        let (next, changed) = set_values(text, &OFF);
        assert!(changed);
        assert_eq!(next, "a: 1\r\n  # note\r\n  force-resource-packs: false\r\n  enable-integrated-pack: false\r\nb: 2\r\n");
    }

    #[test]
    fn leaves_a_file_that_already_says_so_alone() {
        let text = "  force-resource-packs: false # x\n  enable-integrated-pack: false\n";
        let (next, changed) = set_values(text, &OFF);
        assert!(!changed);
        assert_eq!(next, text);
    }

    #[test]
    fn reads_the_port_of_the_bedrock_block_only() {
        let text = "java:\n  port: 25565\nbedrock:\n  # the port\n  address: 0.0.0.0\n  port: 19133 # custom\n  motd1: x\n";
        assert_eq!(read_port(text), Some(19133));
    }

    #[test]
    fn a_port_in_another_block_does_not_count() {
        assert_eq!(read_port("remote:\n  port: 25565\nbedrock:\n  address: auto\n"), None);
    }

    #[test]
    fn ports_below_1024_and_junk_are_ignored() {
        assert_eq!(read_port("bedrock:\n  port: 80\n"), None);
        assert_eq!(read_port("bedrock:\n  port: abc\n"), None);
    }

    #[test]
    fn accepts_a_quoted_port() {
        assert_eq!(read_port("bedrock:\n  port: \"19140\"\n"), Some(19140));
    }
}
