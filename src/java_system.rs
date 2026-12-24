use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{paths, process};

const EXE: &str = if cfg!(windows) { "java.exe" } else { "java" };
const COMPILER: &str = if cfg!(windows) { "javac.exe" } else { "javac" };
const INNER: &str = if cfg!(target_os = "macos") { "Contents/Home" } else { "" };

#[derive(Debug, PartialEq)]
struct Found {
    major: u32,
    home: PathBuf,
    wide: bool,
}

pub fn find(major: u32, jdk: bool) -> Option<PathBuf> {
    candidates()
        .iter()
        .filter_map(|exe| probe(exe))
        .filter(|found| found.major == major && found.wide)
        .find_map(|found| program(&found.home, jdk))
}

fn roots() -> Vec<PathBuf> {
    if cfg!(windows) {
        let Some(programs) = std::env::var_os("ProgramFiles").map(PathBuf::from) else { return Vec::new() };
        ["Java", "Eclipse Adoptium", "Microsoft", "Zulu", "Amazon Corretto", "BellSoft", "Semeru"].iter().map(|vendor| programs.join(vendor)).collect()
    } else if cfg!(target_os = "macos") {
        let shared = PathBuf::from("/Library/Java/JavaVirtualMachines");
        let own = dirs::home_dir().map(|home| home.join("Library/Java/JavaVirtualMachines"));
        std::iter::once(shared).chain(own).collect()
    } else {
        ["/usr/lib/jvm", "/usr/lib64/jvm", "/usr/java"].iter().map(PathBuf::from).collect()
    }
}

fn candidates() -> Vec<PathBuf> {
    let mut all = Vec::new();
    if let Some(home) = std::env::var_os("JAVA_HOME") {
        all.push(PathBuf::from(home).join("bin").join(EXE));
    }
    if let Some(path) = std::env::var_os("PATH") {
        all.extend(std::env::split_paths(&path).map(|dir| dir.join(EXE)));
    }
    for root in roots() {
        let mut homes: Vec<PathBuf> = fs::read_dir(root).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
        homes.sort();
        all.extend(homes.into_iter().map(|home| home.join(INNER).join("bin").join(EXE)));
    }
    let own = paths::root();
    let mut seen = HashSet::new();
    all.into_iter()
        .filter(|exe| exe.is_file() && !exe.starts_with(&own))
        .filter(|exe| !(cfg!(target_os = "macos") && exe == Path::new("/usr/bin/java")))
        .filter(|exe| seen.insert(fs::canonicalize(exe).unwrap_or_else(|_| exe.clone())))
        .collect()
}

fn probe(exe: &Path) -> Option<Found> {
    let mut command = Command::new(exe);
    command.args(["-XshowSettings:properties", "-version"]);
    let output = process::quiet(&mut command).output().ok().filter(|output| output.status.success())?;
    parse(&String::from_utf8_lossy(&output.stderr))
}

fn parse(text: &str) -> Option<Found> {
    let value = |key: &str| {
        text.lines().find_map(|line| {
            let (name, value) = line.split_once('=')?;
            (name.trim() == key).then(|| value.trim().to_string())
        })
    };
    let version = value("java.specification.version")?;
    Some(Found {
        major: version.strip_prefix("1.").unwrap_or(&version).parse().ok()?,
        home: value("java.home")?.into(),
        wide: value("sun.arch.data.model")? == "64",
    })
}

fn program(home: &Path, jdk: bool) -> Option<PathBuf> {
    let has = |dir: &Path, name: &str| dir.join("bin").join(name).is_file();
    let home = if !jdk || has(home, COMPILER) {
        home
    } else {
        home.parent().filter(|parent| home.ends_with("jre") && has(parent, COMPILER))?
    };
    has(home, EXE).then(|| home.join("bin").join(EXE))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(version: &str, home: &str, model: &str) -> String {
        format!("Property settings:\n    java.home = {home}\n    java.specification.version = {version}\n    sun.arch.data.model = {model}\n")
    }

    #[test]
    fn modern_and_old_version_numbers_are_read() {
        assert_eq!(parse(&report("25", "/usr/lib/jvm/25", "64")), Some(Found { major: 25, home: "/usr/lib/jvm/25".into(), wide: true }));
        assert_eq!(parse(&report("1.8", "/opt/jre", "32")), Some(Found { major: 8, home: "/opt/jre".into(), wide: false }));
        assert_eq!(parse("not java"), None);
    }

    #[test]
    fn a_build_tool_needs_a_compiler_next_to_java() {
        let dir = std::env::temp_dir().join(format!("mineshire-system-java-{}", std::process::id()));
        let jre = dir.join("jre");
        fs::create_dir_all(jre.join("bin")).unwrap();
        fs::write(jre.join("bin").join(EXE), b"").unwrap();
        assert_eq!(program(&jre, false), Some(jre.join("bin").join(EXE)));
        assert_eq!(program(&jre, true), None);
        fs::create_dir_all(dir.join("bin")).unwrap();
        fs::write(dir.join("bin").join(EXE), b"").unwrap();
        fs::write(dir.join("bin").join(COMPILER), b"").unwrap();
        assert_eq!(program(&jre, true), Some(dir.join("bin").join(EXE)));
        let _ = fs::remove_dir_all(&dir);
    }
}
