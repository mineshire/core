use std::cmp::Reverse;
use std::fs;
use std::path::Path;
use std::process::Command;

use crate::system::NetworkAddress;

struct Link {
    address: NetworkAddress,
    online: bool,
    speed: Option<u32>,
    routed: bool,
}

pub fn fastest_first(found: Vec<NetworkAddress>, routed: Option<&str>) -> Vec<NetworkAddress> {
    let online = default_routes(&fs::read_to_string("/proc/net/route").unwrap_or_default());
    rank(
        found
            .into_iter()
            .map(|address| Link {
                online: online.contains(&address.interface),
                speed: speed(&address.interface),
                routed: routed == Some(address.address.as_str()),
                address,
            })
            .collect(),
    )
}

fn rank(mut links: Vec<Link>) -> Vec<NetworkAddress> {
    let comparable = links.iter().filter(|link| link.online).all(|link| link.speed.is_some());
    links.sort_by_key(|link| (!link.online, Reverse(link.speed.filter(|_| comparable)), !link.routed, link.address.interface.clone()));
    links.into_iter().map(|link| link.address).collect()
}

fn default_routes(table: &str) -> Vec<String> {
    table
        .lines()
        .skip(1)
        .filter_map(|line| {
            let mut columns = line.split_whitespace();
            let name = columns.next()?;
            (columns.next()? == "00000000").then(|| name.to_string())
        })
        .collect()
}

fn speed(interface: &str) -> Option<u32> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let dir = Path::new("/sys/class/net").join(interface);
    if dir.join("wireless").exists() || dir.join("phy80211").exists() {
        let output = Command::new("iw").args(["dev", interface, "link"]).output().ok()?;
        return wifi_speed(&String::from_utf8_lossy(&output.stdout));
    }
    wired_speed(&fs::read_to_string(dir.join("speed")).ok()?)
}

fn wired_speed(text: &str) -> Option<u32> {
    text.trim().parse().ok().filter(|speed| *speed > 0)
}

fn wifi_speed(text: &str) -> Option<u32> {
    let rate: f64 = text.lines().find_map(|line| line.trim().strip_prefix("tx bitrate:"))?.split_whitespace().next()?.parse().ok()?;
    Some((rate / 2.0) as u32).filter(|speed| *speed > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(interface: &str, online: bool, speed: Option<u32>, routed: bool) -> Link {
        Link { address: NetworkAddress { interface: interface.into(), address: String::new() }, online, speed, routed }
    }

    fn names(links: Vec<Link>) -> Vec<String> {
        rank(links).into_iter().map(|a| a.interface).collect()
    }

    #[test]
    fn the_faster_connection_comes_first_whatever_its_kind() {
        assert_eq!(names(vec![link("eth0", true, Some(100), true), link("wlan0", true, Some(433), false)]), ["wlan0", "eth0"]);
        assert_eq!(names(vec![link("wlan0", true, Some(433), false), link("eth0", true, Some(1000), true)]), ["eth0", "wlan0"]);
    }

    #[test]
    fn an_unknown_speed_leaves_the_choice_to_the_system() {
        assert_eq!(names(vec![link("wlan0", true, Some(433), false), link("eth0", true, None, true)]), ["eth0", "wlan0"]);
    }

    #[test]
    fn a_network_without_a_way_out_goes_last() {
        assert_eq!(names(vec![link("eth1", false, Some(1000), false), link("wlan0", true, Some(100), true)]), ["wlan0", "eth1"]);
    }

    #[test]
    fn speeds_and_routes_are_read_from_what_linux_prints() {
        assert_eq!(wifi_speed("Connected to aa:bb\n\ttx bitrate: 866.7 MBit/s VHT-MCS 9\n"), Some(433));
        assert_eq!(wifi_speed("Not connected."), None);
        assert_eq!(wired_speed("1000\n"), Some(1000));
        assert_eq!(wired_speed("-1\n"), None);
        assert_eq!(default_routes("Iface Destination Gateway\nwlo1 00000000 0101A8C0\nwlo1 0001A8C0 00000000\n"), ["wlo1"]);
    }
}
