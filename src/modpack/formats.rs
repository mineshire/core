use super::*;

#[derive(Deserialize)]
struct MrIndex {
    name: String,
    files: Vec<MrFile>,
    dependencies: HashMap<String, String>,
}

#[derive(Deserialize)]
struct MrFile {
    path: String,
    #[serde(default)]
    hashes: HashMap<String, String>,
    #[serde(default)]
    env: Option<MrEnv>,
    downloads: Vec<String>,
}

#[derive(Deserialize)]
struct MrEnv {
    server: Option<String>,
    client: Option<String>,
}

pub(super) fn modrinth(text: &str) -> Result<PackInfo, String> {
    let index: MrIndex = serde_json::from_str(text).map_err(|e| format!("The modpack’s file list is damaged: {e}"))?;
    let mc_version = index.dependencies.get("minecraft").cloned().ok_or("This pack doesn’t say which Minecraft version it is for.")?;
    let (loader, loader_version) = [("fabric-loader", "fabric"), ("quilt-loader", "quilt"), ("neoforge", "neoforge"), ("forge", "forge")]
        .iter()
        .find_map(|(key, name)| index.dependencies.get(*key).map(|v| (name.to_string(), v.clone())))
        .ok_or("This pack doesn’t say which mod loader it needs.")?;

    let mut files = Vec::new();
    let mut client_files = Vec::new();
    let mut client_only = 0;
    for file in index.files {
        let server_side = file.env.as_ref().and_then(|e| e.server.as_deref()) != Some("unsupported");
        let client_side = file.env.as_ref().and_then(|e| e.client.as_deref()) != Some("unsupported");
        if !server_side {
            client_only += 1;
        }
        if !server_side && !client_side {
            continue;
        }
        let url = file
            .downloads
            .iter()
            .find(|u| allowed_host(u))
            .ok_or_else(|| format!("“{}” has no download link from a host Mineshire trusts.", file.path))?;
        let sha1 = file
            .hashes
            .get("sha1")
            .cloned()
            .ok_or_else(|| format!("“{}” has no checksum in the pack, so Mineshire won’t download it.", file.path))?;
        let fetch = FetchFile { url: url.clone(), path: file.path, sha1: Some(sha1), sha256: None };
        if client_side {
            client_files.push(fetch.clone());
        }
        if server_side {
            files.push(fetch);
        }
    }

    Ok(PackInfo {
        name: index.name,
        mc_version,
        loader,
        loader_version: Some(loader_version),
        files,
        curse_files: Vec::new(),
        overrides: vec!["overrides".into(), "server-overrides".into()],
        client_only,
        client_files,
        client_overrides: vec!["overrides".into(), "client-overrides".into()],
    })
}

#[derive(Deserialize)]
struct CfManifest {
    name: String,
    minecraft: CfMinecraft,
    files: Vec<CfRef>,
    #[serde(default)]
    overrides: Option<String>,
}

#[derive(Deserialize)]
struct CfMinecraft {
    version: String,
    #[serde(rename = "modLoaders", default)]
    mod_loaders: Vec<CfLoader>,
}

#[derive(Deserialize)]
struct CfLoader {
    id: String,
    #[serde(default)]
    primary: bool,
}

#[derive(Deserialize)]
struct CfRef {
    #[serde(rename = "projectID")]
    project_id: u64,
    #[serde(rename = "fileID")]
    file_id: u64,
    #[serde(default = "yes")]
    required: bool,
}

fn yes() -> bool {
    true
}

pub(super) fn curseforge(text: &str) -> Result<PackInfo, String> {
    let manifest: CfManifest = serde_json::from_str(text).map_err(|e| format!("The modpack’s file list is damaged: {e}"))?;
    let chosen = manifest
        .minecraft
        .mod_loaders
        .iter()
        .find(|l| l.primary)
        .or_else(|| manifest.minecraft.mod_loaders.first())
        .ok_or("This pack doesn’t say which mod loader it needs.")?;
    let (loader, version) = chosen.id.split_once('-').ok_or("The pack’s mod loader isn’t written in a form Mineshire knows.")?;
    if !["forge", "fabric", "neoforge", "quilt"].contains(&loader) {
        return Err(format!("Mineshire can’t install packs for “{loader}”."));
    }

    let overrides = manifest.overrides.unwrap_or_else(|| "overrides".into());
    Ok(PackInfo {
        name: manifest.name,
        mc_version: manifest.minecraft.version,
        loader: loader.to_string(),
        loader_version: Some(version.to_string()),
        files: Vec::new(),
        curse_files: manifest.files.iter().filter(|f| f.required).map(|f| CurseRef { project_id: f.project_id, file_id: f.file_id }).collect(),
        client_overrides: vec![overrides.clone()],
        overrides: vec![overrides],
        client_only: 0,
        client_files: Vec::new(),
    })
}
