use std::fs;
use std::io::ErrorKind;

use super::paths;

fn file() -> std::path::PathBuf {
    paths::root().join("notify-targets.json")
}

pub fn read() -> Result<String, String> {
    match fs::read_to_string(file()) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("The notification list couldn’t be read: {e}")),
    }
}

pub fn write(json: &str) -> Result<(), String> {
    let parsed: serde_json::Value = serde_json::from_str(json).map_err(|_| "The notification list isn’t valid.".to_string())?;
    if !parsed.is_object() {
        return Err("The notification list isn’t valid.".into());
    }
    let path = file();
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let temp = path.with_extension("json.part");
    fs::write(&temp, json).map_err(|e| format!("The notification list couldn’t be saved: {e}"))?;
    fs::rename(&temp, &path).map_err(|e| format!("The notification list couldn’t be saved: {e}"))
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
