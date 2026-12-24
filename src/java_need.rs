use std::fs;
use std::io::Read;
use std::path::Path;

use super::{download, meta, paths};

const MOJANG_RUNTIMES: &str = "https://launchermeta.mojang.com/v1/products/java-runtime/2ec0cc96c44e5a76b9c8b7c39df7210883d12871/all.json";

fn class_java(header: &[u8]) -> Option<u32> {
    if header.len() < 8 || header[..4] != [0xCA, 0xFE, 0xBA, 0xBE] {
        return None;
    }
    let version = u32::from(u16::from_be_bytes([header[6], header[7]]));
    version.checked_sub(44).filter(|n| *n >= 1)
}

fn main_class_java(zip: &mut zip::ZipArchive<fs::File>) -> Option<u32> {
    let mut main = None;
    for file in ["paper-plugin.yml", "plugin.yml"] {
        let mut text = String::new();
        let Ok(entry) = zip.by_name(file) else { continue };
        if entry.take(1024 * 1024).read_to_string(&mut text).is_err() {
            continue;
        }
        main = text
            .lines()
            .find_map(|line| line.strip_prefix("main:"))
            .map(|value| value.trim().trim_matches(|c| c == '"' || c == '\'').to_string())
            .filter(|value| !value.is_empty());
        if main.is_some() {
            break;
        }
    }
    let entry = format!("{}.class", main?.replace('.', "/"));
    let mut header = [0u8; 8];
    zip.by_name(&entry).ok()?.read_exact(&mut header).ok()?;
    class_java(&header)
}

pub fn jar_java(path: &Path) -> Option<u32> {
    let mut zip = zip::ZipArchive::new(path.is_file().then(|| fs::File::open(path).ok()).flatten()?).ok()?;
    let main = main_class_java(&mut zip);
    let spread = spread_java(&mut zip);
    main.into_iter().chain(spread).max()
}

fn spread_java(zip: &mut zip::ZipArchive<fs::File>) -> Option<u32> {
    let names: Vec<usize> = (0..zip.len())
        .filter(|&i| {
            zip.name_for_index(i)
                .is_some_and(|n| n.ends_with(".class") && !n.starts_with("META-INF/") && !n.ends_with("module-info.class"))
        })
        .collect();
    if names.is_empty() {
        return None;
    }
    let step = (names.len() / 15).max(1);
    let mut seen: Vec<u32> = names
        .iter()
        .step_by(step)
        .filter_map(|&i| {
            let mut header = [0u8; 8];
            zip.by_index(i).ok()?.read_exact(&mut header).ok()?;
            class_java(&header)
        })
        .collect();
    seen.sort_unstable();
    seen.get(seen.len() / 2).copied()
}

pub fn addons_need(id: &str) -> Option<u32> {
    let dir = paths::server_dir(id);
    ["plugins", "mods"]
        .iter()
        .filter_map(|folder| fs::read_dir(dir.join(folder)).ok())
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("jar")))
        .filter_map(|p| jar_java(&p))
        .max()
}

pub async fn mojang_majors() -> Result<Vec<u32>, String> {
    let text = download::text(MOJANG_RUNTIMES).await?;
    let all: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let mut majors: Vec<u32> = all
        .get("windows-x64")
        .and_then(|v| v.as_object())
        .into_iter()
        .flat_map(|components| components.values())
        .filter_map(|list| list.get(0)?.get("version")?.get("name")?.as_str())
        .filter_map(|name| name.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().ok())
        .filter(|major| *major >= 8)
        .collect();
    majors.sort_unstable();
    majors.dedup();
    Ok(majors)
}

pub async fn raise_for_addons(id: &str) -> Result<Option<u32>, String> {
    let Some(current) = meta::read(id)?.java_major else { return Ok(None) };
    let owned = id.to_string();
    let need = crate::rt::spawn_blocking(move || addons_need(&owned)).await.map_err(|e| e.to_string())?;
    let Some(need) = need.filter(|n| *n > current) else { return Ok(None) };
    let target = mojang_majors().await.ok().and_then(|list| list.into_iter().find(|m| *m >= need)).unwrap_or(need);
    if target <= current {
        return Ok(None);
    }
    let _turn = meta::turn();
    let mut server = meta::read(id)?;
    server.java_major = Some(target);
    meta::write(&server)?;
    Ok(Some(target))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn class(major: u16) -> Vec<u8> {
        let mut bytes = vec![0xCA, 0xFE, 0xBA, 0xBE, 0, 0];
        bytes.extend(major.to_be_bytes());
        bytes
    }

    fn jar(name: &str, entries: &[(&str, Vec<u8>)]) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("mineshire-javaneed-{name}-{}.jar", std::process::id()));
        let mut writer = zip::ZipWriter::new(fs::File::create(&path).unwrap());
        for (entry, body) in entries {
            writer.start_file(*entry, zip::write::SimpleFileOptions::default()).unwrap();
            writer.write_all(body).unwrap();
        }
        writer.finish().unwrap();
        path
    }

    #[test]
    fn reads_the_java_a_class_was_built_for() {
        assert_eq!(class_java(&class(52)), Some(8));
        assert_eq!(class_java(&class(65)), Some(21));
        assert_eq!(class_java(&class(69)), Some(25));
        assert_eq!(class_java(b"not a class file"), None);
    }

    #[test]
    fn a_jar_built_for_java_25_asks_for_it() {
        let path = jar("new", &[("a/A.class", class(69)), ("a/B.class", class(69)), ("a/C.class", class(69))]);
        assert_eq!(jar_java(&path), Some(25));
    }

    #[test]
    fn a_plugin_whose_main_class_needs_a_newer_java_asks_for_it_even_when_most_classes_are_older() {
        let mut entries: Vec<(String, Vec<u8>)> = (0..9).map(|i| (format!("lib/C{i}.class"), class(52))).collect();
        entries.push(("com/example/Main.class".into(), class(69)));
        entries.push(("plugin.yml".into(), b"name: Example\nmain: com.example.Main\nversion: 1\n".to_vec()));
        let borrowed: Vec<(&str, Vec<u8>)> = entries.iter().map(|(n, b)| (n.as_str(), b.clone())).collect();
        let path = jar("main", &borrowed);
        assert_eq!(jar_java(&path), Some(25));
    }

    #[test]
    fn a_stray_newer_class_or_a_versions_folder_does_not_raise_it() {
        let mut entries: Vec<(String, Vec<u8>)> = (0..9).map(|i| (format!("mod/C{i}.class"), class(52))).collect();
        entries.push(("lib/Shaded.class".into(), class(65)));
        entries.push(("META-INF/versions/9/module-info.class".into(), class(53)));
        entries.push(("META-INF/versions/21/mod/D.class".into(), class(65)));
        let borrowed: Vec<(&str, Vec<u8>)> = entries.iter().map(|(n, b)| (n.as_str(), b.clone())).collect();
        let path = jar("mixed", &borrowed);
        assert_eq!(jar_java(&path), Some(8));
    }
}
