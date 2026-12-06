//! Which of this computer's addresses are on the network a phone at home is on.
//!
//! A computer has several: one per cable and radio, and more for a VPN, for containers and for
//! virtual machines. A phone on the Wi-Fi reaches only the first kind, so asking the system
//! which address it would use to reach the internet is not enough: with a VPN up, that is the
//! VPN's.

use std::net::Ipv4Addr;

/// One address a phone on the same network can reach this computer at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Home {
    pub ip: Ipv4Addr,
    /// Where to send something meant for everyone on that network.
    pub everyone: Ipv4Addr,
}

/// This computer's addresses on home networks, the likeliest first.
pub fn homes() -> Vec<Home> {
    let interfaces = if_addrs::get_if_addrs().unwrap_or_default();
    choose(
        interfaces
            .iter()
            .filter_map(|interface| match &interface.addr {
                if_addrs::IfAddr::V4(v4) => Some((interface.name.as_str(), v4.ip, v4.netmask)),
                if_addrs::IfAddr::V6(_) => None,
            }),
    )
}

/// Interfaces that are not a cable or a radio to the home network, by how their names begin.
const NOT_HOME: &[&str] = &[
    "lo",
    "tun",
    "tap",
    "wg",
    "utun",
    "ppp",
    "ipsec",
    "docker",
    "br-",
    "veth",
    "virbr",
    "vmnet",
    "vbox",
    "tailscale",
    "zt",
    "awdl",
    "llw",
    "bridge",
    "podman",
    "cni",
    "flannel",
    "lxc",
];

fn choose<'a>(interfaces: impl Iterator<Item = (&'a str, Ipv4Addr, Ipv4Addr)>) -> Vec<Home> {
    let mut found: Vec<(bool, Home)> = interfaces
        .filter(|(name, ip, _)| {
            let name = name.to_ascii_lowercase();
            ip.is_private() && !NOT_HOME.iter().any(|other| name.starts_with(other))
        })
        .map(|(name, ip, mask)| {
            let everyone = Ipv4Addr::from(u32::from(ip) | !u32::from(mask));
            // A cable or a radio by its usual names goes before anything unrecognised.
            let usual = ["en", "eth", "wl", "wi-fi", "ethernet"]
                .iter()
                .any(|usual| name.to_ascii_lowercase().starts_with(usual));
            (!usual, Home { ip, everyone })
        })
        .collect();
    found.sort_by_key(|(unusual, _)| *unusual);
    found.into_iter().map(|(_, home)| home).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(text: &str) -> Ipv4Addr {
        text.parse().unwrap()
    }

    #[test]
    fn the_home_network_is_chosen_over_a_vpn_and_containers() {
        let homes = choose(
            [
                ("lo", ip("127.0.0.1"), ip("255.0.0.0")),
                ("tun0", ip("10.8.0.2"), ip("255.255.0.0")),
                ("docker0", ip("172.17.0.1"), ip("255.255.0.0")),
                ("br-0123456789ab", ip("172.18.0.1"), ip("255.255.0.0")),
                ("eth0", ip("192.168.1.20"), ip("255.255.255.0")),
            ]
            .into_iter(),
        );
        assert_eq!(
            homes,
            vec![Home {
                ip: ip("192.168.1.20"),
                everyone: ip("192.168.1.255"),
            }]
        );
    }

    #[test]
    fn an_address_the_internet_can_see_is_not_a_home() {
        let homes = choose([("eth0", ip("203.0.113.5"), ip("255.255.255.0"))].into_iter());
        assert!(homes.is_empty());
    }

    #[test]
    fn a_cable_or_radio_goes_before_an_interface_of_no_known_kind() {
        let homes = choose(
            [
                ("mystery0", ip("10.9.0.2"), ip("255.255.255.0")),
                ("wlp3s0", ip("192.168.0.14"), ip("255.255.255.0")),
            ]
            .into_iter(),
        );
        assert_eq!(homes[0].ip, ip("192.168.0.14"));
        assert_eq!(homes.len(), 2);
    }
}
