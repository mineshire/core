pub struct Kind {
    pub kind: &'static str,
    pub loaders: &'static [&'static str],
    pub folder: &'static str,
    pub modrinth_only: bool,
    pub hangar: bool,
}

const fn kind(kind: &'static str, loaders: &'static [&'static str], folder: &'static str) -> Kind {
    Kind { kind, loaders, folder, modrinth_only: false, hangar: false }
}

pub fn kind_of(provider: &str) -> Option<Kind> {
    Some(match provider {
        "paper" | "leaf" => Kind { hangar: true, ..kind("plugin", &["paper", "spigot", "bukkit"], "plugins") },
        "purpur" => Kind { hangar: true, ..kind("plugin", &["purpur", "paper", "spigot", "bukkit"], "plugins") },
        "folia" => Kind { hangar: true, ..kind("plugin", &["folia"], "plugins") },
        "spigot" => kind("plugin", &["spigot", "bukkit"], "plugins"),
        "craftbukkit" => kind("plugin", &["bukkit"], "plugins"),
        "spongevanilla" => Kind { modrinth_only: true, ..kind("plugin", &["sponge"], "mods") },
        "fabric" => kind("mod", &["fabric"], "mods"),
        "quilt" => kind("mod", &["quilt", "fabric"], "mods"),
        "forge" => kind("mod", &["forge"], "mods"),
        "neoforge" => kind("mod", &["neoforge"], "mods"),
        _ => return None,
    })
}

pub fn noun(kind: &Kind) -> &'static str {
    if kind.kind == "plugin" {
        "plugin"
    } else {
        "mod"
    }
}
