use std::fs;
use std::io::ErrorKind;

use super::paths;

fn file() -> std::path::PathBuf {
    paths::root().join("settings.json")
}

pub fn read() -> Result<String, String> {
    match fs::read_to_string(file()) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("The settings file couldn’t be read: {e}")),
    }
}

pub fn value(id: &str) -> Option<serde_json::Value> {
    let parsed: serde_json::Value = serde_json::from_str(&read().ok()?).ok()?;
    parsed.get("values")?.get(id).cloned()
}

pub fn java_extras() -> Vec<String> {
    let mut args = Vec::new();
    if value("java.utf8").and_then(|v| v.as_bool()).unwrap_or(true) {
        args.extend(["-Dfile.encoding=UTF-8", "-Dsun.stdout.encoding=UTF-8", "-Dsun.stderr.encoding=UTF-8"].map(String::from));
    }
    if value("java.englishLocale").and_then(|v| v.as_bool()).unwrap_or(true) {
        args.extend(["-Duser.language=en", "-Duser.country=US"].map(String::from));
    }
    if let Some(text) = value("java.extraArgs").and_then(|v| v.as_str().map(String::from)) {
        args.extend(text.split_whitespace().map(String::from));
    }
    args
}

pub fn write(json: &str) -> Result<(), String> {
    let parsed: serde_json::Value = serde_json::from_str(json).map_err(|_| "The settings aren’t valid.".to_string())?;
    if !parsed.is_object() {
        return Err("The settings aren’t valid.".into());
    }
    let path = file();
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let temp = path.with_extension("json.part");
    fs::write(&temp, json).map_err(|e| format!("The settings couldn’t be saved: {e}"))?;
    fs::rename(&temp, &path).map_err(|e| format!("The settings couldn’t be saved: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_text_that_is_not_an_object() {
        assert!(write("[1, 2]").is_err());
        assert!(write("not json").is_err());
    }
}
