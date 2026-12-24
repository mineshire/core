use base64::Engine;

mod draw;
mod model;
mod packs;
mod vanilla;

#[cfg(test)]
mod tests;

use packs::{safe_name, Assets};
pub use vanilla::prune;

fn parse(item: &str) -> Option<(String, String)> {
    let (ns, path) = packs::split(item);
    (safe_name(ns) && safe_name(path) && !ns.contains('/')).then(|| (ns.to_string(), path.to_string()))
}

pub fn prepare(edition: &str, version: &str) {
    if edition == "java" {
        let version = version.to_string();
        crate::rt::spawn(async move {
            let _ = vanilla::pack(&version).await;
        });
    }
}

pub async fn picture(id: &str, item: &str) -> Result<Option<String>, String> {
    let meta = crate::meta::read(id)?;
    if meta.edition != "java" {
        return Ok(None);
    }
    draw_item(&meta.version, Some(crate::paths::server_dir(id).join("mods")), item).await
}

pub async fn vanilla_picture(version: &str, item: &str) -> Result<Option<String>, String> {
    draw_item(version, None, item).await
}

async fn draw_item(version: &str, mods_dir: Option<std::path::PathBuf>, item: &str) -> Result<Option<String>, String> {
    let (ns, path) = parse(item).ok_or_else(|| format!("“{item}” isn’t an item id."))?;
    let vanilla = vanilla::pack(version).await.ok();
    let png = crate::rt::spawn_blocking(move || {
        let assets = Assets { vanilla, mods: mods_dir.map(|d| packs::mods(&d)).unwrap_or_default() };
        let look = model::look(&assets, &ns, &path)?;
        draw::encode(&draw::render(&assets, &look)?)
    })
    .await
    .map_err(|e| e.to_string())?;
    Ok(png.map(|bytes| format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes))))
}
