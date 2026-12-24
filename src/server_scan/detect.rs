use super::*;

pub(super) fn read_properties(root: &Path) -> std::collections::HashMap<String, String> {
    let text = fs::read_to_string(root.join("server.properties")).unwrap_or_default();
    text.lines()
        .map(str::trim)
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect()
}

pub(super) fn provider_in(name: &str) -> Option<&'static str> {
    let name = name.to_lowercase();
    const KNOWN: [(&str, &str); 11] = [
        ("neoforge", "neoforge"),
        ("craftbukkit", "craftbukkit"),
        ("spongevanilla", "spongevanilla"),
        ("purpur", "purpur"),
        ("folia", "folia"),
        ("paper", "paper"),
        ("leaf", "leaf"),
        ("spigot", "spigot"),
        ("fabric", "fabric"),
        ("quilt", "quilt"),
        ("forge", "forge"),
    ];
    KNOWN.iter().find(|(word, _)| name.contains(word)).map(|(_, id)| *id)
}

pub(super) fn version_in(text: &str) -> Option<String> {
    let found = Regex::new(r"\b(\d{1,2}\.\d{1,2}(?:\.\d{1,2})?)\b").ok()?.captures(text)?;
    Some(found[1].to_string())
}

pub(super) fn read_script(root: &Path, scripts: &mut Vec<String>) -> (Option<String>, Option<f64>) {
    let (mut jar, mut memory) = (None, None);
    let jar_re = Regex::new(r#"-jar\s+"?([^\s"]+\.jar)"?"#).unwrap();
    let mem_re = Regex::new(r"-Xmx(\d+)([GgMm])").unwrap();
    let Ok(entries) = fs::read_dir(root) else { return (None, None) };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let small = entry.metadata().is_ok_and(|m| m.is_file() && m.len() < 64 * 1024);
        if !small || !(has_extension(&path, "bat") || has_extension(&path, "sh") || has_extension(&path, "cmd") || name == "user_jvm_args.txt") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else { continue };
        if has_extension(&path, "bat") || has_extension(&path, "sh") || has_extension(&path, "cmd") {
            scripts.push(name.clone());
        }
        if jar.is_none() {
            jar = jar_re.captures(&text).map(|c| c[1].to_string());
        }
        if memory.is_none() {
            memory = mem_re.captures(&text).and_then(|c| {
                let n: f64 = c[1].parse().ok()?;
                Some(if c[2].eq_ignore_ascii_case("g") { n } else { n / 1024.0 })
            });
        }
    }
    (jar, memory)
}

pub(super) fn modern_loader(root: &Path) -> Option<(&'static str, String, String)> {
    for (id, folder) in [("neoforge", "libraries/net/neoforged/neoforge"), ("forge", "libraries/net/minecraftforge/forge")] {
        let Ok(entries) = fs::read_dir(root.join(folder)) else { continue };
        for entry in entries.flatten() {
            let build = entry.file_name().to_string_lossy().into_owned();
            if entry.path().join("win_args.txt").is_file() || entry.path().join("unix_args.txt").is_file() {
                return Some((id, format!("{folder}/{build}"), build));
            }
        }
    }
    None
}

pub(super) fn neoforge_minecraft(build: &str) -> Option<String> {
    let mut parts = build.split('.');
    let (major, minor) = (parts.next()?.parse::<u32>().ok()?, parts.next()?.parse::<u32>().ok()?);
    Some(if minor == 0 { format!("1.{major}") } else { format!("1.{major}.{minor}") })
}

pub(super) fn count_jars(dir: &Path) -> u32 {
    fs::read_dir(dir).map(|e| e.flatten().filter(|f| has_extension(&f.path(), "jar")).count() as u32).unwrap_or(0)
}
