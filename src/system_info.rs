use serde::Serialize;
use sysinfo::{CpuRefreshKind, RefreshKind, System};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemInfo {
    pub os: String,
    pub kernel: String,
    pub arch: String,
    pub cpu: String,
    pub logical_cores: usize,
    pub physical_cores: Option<usize>,
    pub uptime_secs: u64,
    pub data_folder: String,
}

pub fn shown_path(path: &std::path::Path) -> String {
    let text = path.to_string_lossy().into_owned();
    match dirs::home_dir() {
        Some(home) if path.starts_with(&home) => format!("~{}", text[home.to_string_lossy().len()..].replace('\\', "/")),
        _ => text,
    }
}

pub fn info() -> SystemInfo {
    let system = System::new_with_specifics(RefreshKind::nothing().with_cpu(CpuRefreshKind::nothing().with_frequency()));
    let cpus = system.cpus();
    SystemInfo {
        os: System::long_os_version().or_else(System::name).unwrap_or_else(|| "Unknown".into()),
        kernel: System::kernel_version().unwrap_or_default(),
        arch: System::cpu_arch(),
        cpu: cpus.first().map(|c| c.brand().trim().to_string()).filter(|b| !b.is_empty()).unwrap_or_else(|| "Unknown".into()),
        logical_cores: cpus.len(),
        physical_cores: System::physical_core_count(),
        uptime_secs: System::uptime(),
        data_folder: shown_path(&crate::paths::root()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_home_folder_is_not_spelled_out() {
        let Some(home) = dirs::home_dir() else { return };
        assert_eq!(shown_path(&home.join(".mineshire")), "~/.mineshire");
        assert_eq!(shown_path(std::path::Path::new("/definitely/elsewhere")), "/definitely/elsewhere");
    }

    #[test]
    fn this_computer_has_a_system_and_some_cores() {
        let found = info();
        assert!(!found.os.is_empty() && !found.cpu.is_empty());
        assert!(found.logical_cores >= 1);
    }
}
