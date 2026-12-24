use crate::settings;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Permission {
    Read,
    Console,
    Commands,
    Control,
    FilesRead,
    FilesWrite,
    Addons,
    Worlds,
    Create,
    Backups,
    Delete,
}

pub const ALL: [Permission; 11] = [
    Permission::Read,
    Permission::Console,
    Permission::Commands,
    Permission::Control,
    Permission::FilesRead,
    Permission::FilesWrite,
    Permission::Addons,
    Permission::Worlds,
    Permission::Create,
    Permission::Backups,
    Permission::Delete,
];

impl Permission {
    pub fn setting(self) -> &'static str {
        match self {
            Permission::Read => "mcp.read",
            Permission::Console => "mcp.console",
            Permission::Commands => "mcp.commands",
            Permission::Control => "mcp.control",
            Permission::FilesRead => "mcp.filesRead",
            Permission::FilesWrite => "mcp.filesWrite",
            Permission::Addons => "mcp.addons",
            Permission::Worlds => "mcp.worlds",
            Permission::Create => "mcp.create",
            Permission::Backups => "mcp.backups",
            Permission::Delete => "mcp.delete",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Permission::Read => "See my servers",
            Permission::Console => "Read the console",
            Permission::Commands => "Send console commands",
            Permission::Control => "Start and stop servers",
            Permission::FilesRead => "Read server files",
            Permission::FilesWrite => "Change server files",
            Permission::Addons => "Install plugins and mods",
            Permission::Worlds => "Manage worlds",
            Permission::Create => "Create servers",
            Permission::Backups => "Manage backups",
            Permission::Delete => "Delete servers",
        }
    }

    pub fn granted(self) -> bool {
        flag(self.setting())
    }

    pub fn check(self) -> Result<(), String> {
        if self.granted() {
            Ok(())
        } else {
            Err(format!("This is switched off. Ask the owner to turn on “{}” in Mineshire, under Settings, AI access.", self.label()))
        }
    }
}

pub fn enabled() -> bool {
    flag("mcp.enabled")
}

fn flag(id: &str) -> bool {
    settings::value(id).and_then(|v| v.as_bool()).unwrap_or(false)
}
