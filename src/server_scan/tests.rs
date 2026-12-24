use super::*;

fn fresh(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mineshire-scan-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn reads_a_paper_server() {
    let dir = fresh("paper");
    fs::write(dir.join("server.properties"), "server-port=25570\nmax-players=12\nonline-mode=false\nlevel-name=world\n").unwrap();
    fs::write(dir.join("paper-1.21.1-130.jar"), "x").unwrap();
    fs::write(dir.join("run.bat"), "java -Xmx6G -jar paper-1.21.1-130.jar nogui\npause").unwrap();
    fs::write(dir.join("version_history.json"), r#"{"currentVersion":"git-Paper-130 (MC: 1.21.1)"}"#).unwrap();
    fs::write(dir.join("eula.txt"), "eula=false\n").unwrap();
    fs::create_dir_all(dir.join("world")).unwrap();
    fs::write(dir.join("world").join("level.dat"), "x").unwrap();
    fs::create_dir_all(dir.join("plugins")).unwrap();
    fs::write(dir.join("plugins").join("a.jar"), "x").unwrap();

    let found = inspect(&dir).unwrap();
    assert_eq!(found.edition, "java");
    assert_eq!(found.provider.as_deref(), Some("paper"));
    assert_eq!(found.version.as_deref(), Some("1.21.1"));
    assert_eq!((found.port, found.max_players, found.online_mode), (Some(25570), Some(12), Some(false)));
    assert_eq!(found.memory_gb, Some(6.0));
    assert!(!found.eula_accepted);
    assert_eq!((found.worlds, found.plugins), (1, 1));
    assert_eq!(found.launches.len(), 1);
    assert!(found.notes.iter().any(|n| n.contains("run.bat")));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn reads_a_modern_forge_server_inside_a_folder() {
    let base = fresh("forge");
    let dir = base.join("MyServer");
    let build = dir.join("libraries/net/minecraftforge/forge/1.20.1-47.2.0");
    fs::create_dir_all(&build).unwrap();
    fs::write(build.join("win_args.txt"), "x").unwrap();
    fs::write(dir.join("server.properties"), "").unwrap();
    let found = inspect(&base).unwrap();
    assert_eq!(found.provider.as_deref(), Some("forge"));
    assert_eq!(found.version.as_deref(), Some("1.20.1"));
    match &found.launches[0].launch {
        Launch::Java { args } => assert_eq!(args[0], "@libraries/net/minecraftforge/forge/1.20.1-47.2.0/{os}_args.txt"),
        _ => panic!("expected a Java launch"),
    }
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn refuses_a_folder_that_is_no_server() {
    let dir = fresh("nothing");
    fs::write(dir.join("notes.txt"), "hi").unwrap();
    assert!(inspect(&dir).is_err());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn neoforge_versions_map_to_minecraft() {
    assert_eq!(neoforge_minecraft("21.1.77").as_deref(), Some("1.21.1"));
    assert_eq!(neoforge_minecraft("21.0.5").as_deref(), Some("1.21"));
}
