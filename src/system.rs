use serde::Serialize;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use sysinfo::{Disks, System};

#[derive(Serialize)]
pub struct SystemMemory {
    pub total: u64,
    pub available: u64,
}

pub fn memory() -> SystemMemory {
    let mut system = System::new();
    system.refresh_memory();

    SystemMemory {
        total: system.total_memory(),
        available: system.available_memory(),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemUsage {
    pub cpu: f32,
    pub memory_used: u64,
    pub memory_total: u64,
    pub disk_free: u64,
    pub disk_total: u64,
}

const DRIVE_EVERY: Duration = Duration::from_secs(10);

struct Shared {
    system: System,
    drive: Option<(Instant, u64, u64)>,
}

fn shared() -> &'static Mutex<Shared> {
    static SHARED: OnceLock<Mutex<Shared>> = OnceLock::new();
    SHARED.get_or_init(|| Mutex::new(Shared { system: System::new(), drive: None }))
}

fn read_drive() -> (u64, u64) {
    let root = crate::paths::root();
    let disks = Disks::new_with_refreshed_list();
    disks
        .list()
        .iter()
        .filter(|d| root.starts_with(d.mount_point()))
        .max_by_key(|d| d.mount_point().as_os_str().len())
        .map_or((0, 0), |d| (d.available_space(), d.total_space()))
}

pub fn usage() -> SystemUsage {
    let mut shared = shared().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    shared.system.refresh_cpu_usage();
    shared.system.refresh_memory();

    let stale = shared.drive.is_none_or(|(at, _, _)| at.elapsed() >= DRIVE_EVERY);
    if stale {
        let (free, total) = read_drive();
        shared.drive = Some((Instant::now(), free, total));
    }
    let (_, disk_free, disk_total) = shared.drive.unwrap_or((Instant::now(), 0, 0));

    SystemUsage {
        cpu: shared.system.global_cpu_usage(),
        memory_used: shared.system.used_memory(),
        memory_total: shared.system.total_memory(),
        disk_free,
        disk_total,
    }
}

pub fn local_address() -> Option<String> {
    let routed = routed_address();
    if routed.as_deref().and_then(|a| a.parse().ok()).is_some_and(|ip| !private(ip)) {
        return routed;
    }
    local_addresses().into_iter().next().map(|a| a.address).or(routed)
}

fn routed_address() -> Option<String> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    Some(socket.local_addr().ok()?.ip().to_string())
}

#[derive(Serialize, Clone, PartialEq, Eq, Debug)]
pub struct NetworkAddress {
    pub interface: String,
    pub address: String,
}

fn private(ip: std::net::Ipv4Addr) -> bool {
    ip.is_private() && !ip.is_loopback() && !ip.is_link_local()
}

fn virtual_interface(name: &str) -> bool {
    ["lo", "docker", "veth", "br-", "virbr", "cni", "flannel", "cali", "podman", "tailscale", "zt", "tun", "tap", "wg", "ppp"].iter().any(|prefix| name.starts_with(prefix))
}

pub fn local_addresses() -> Vec<NetworkAddress> {
    let routed = routed_address();
    let networks = sysinfo::Networks::new_with_refreshed_list();
    let mut found: Vec<NetworkAddress> = Vec::new();
    for (name, data) in &networks {
        if virtual_interface(name) {
            continue;
        }
        for network in data.ip_networks() {
            if let std::net::IpAddr::V4(ip) = network.addr {
                if private(ip) && !found.iter().any(|f| f.address == ip.to_string()) {
                    found.push(NetworkAddress { interface: name.clone(), address: ip.to_string() });
                }
            }
        }
    }
    crate::links::fastest_first(found, routed.as_deref())
}

#[cfg(test)]
mod address_tests {
    use super::*;

    #[test]
    fn only_home_network_addresses_of_real_interfaces_are_listed() {
        for found in local_addresses() {
            let ip: std::net::Ipv4Addr = found.address.parse().unwrap();
            assert!(private(ip), "{}", found.address);
            assert!(!virtual_interface(&found.interface), "{}", found.interface);
        }
    }

    #[test]
    fn container_and_tunnel_interfaces_are_skipped() {
        for name in ["lo", "docker0", "veth12ab", "br-1f2e", "virbr0", "tailscale0", "tun0", "wg0"] {
            assert!(virtual_interface(name), "{name}");
        }
        assert!(!virtual_interface("eth0") && !virtual_interface("wlan0") && !virtual_interface("end0"));
    }

}
