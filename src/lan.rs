use std::net::{IpAddr, Ipv4Addr};
use std::path::Path;

use anyhow::{Context, Result, bail};
use nix::ifaddrs::getifaddrs;
use nix::net::if_::InterfaceFlags;

/// The one network interface on which the viewer is available.
#[derive(Clone, Copy)]
pub struct Lan {
    address: Ipv4Addr,
    netmask: Ipv4Addr,
}

impl Lan {
    /// Find a local IPv4 address, preferring an active Ethernet or Wi-Fi device.
    pub fn resolve(requested: Option<Ipv4Addr>) -> Result<Self> {
        let mut candidates = getifaddrs().context("Could not list network interfaces")?
            .filter_map(|interface| {
                let address = interface.address?.as_sockaddr_in()?.ip();
                let netmask = interface.netmask?.as_sockaddr_in()?.ip();
                let active = interface.flags.contains(InterfaceFlags::IFF_UP);
                let connected = interface.flags.contains(InterfaceFlags::IFF_RUNNING);
                let point_to_point = interface.flags.contains(InterfaceFlags::IFF_POINTOPOINT);

                if !active || !is_local(address) || netmask.is_unspecified() {
                    return None;
                }
                if let Some(requested) = requested {
                    if requested != address {
                        return None;
                    }
                } else if !connected || point_to_point || address.is_loopback() {
                    return None;
                }

                let physical = Path::new("/sys/class/net")
                    .join(&interface.interface_name)
                    .join("device")
                    .exists();
                Some((!physical, address.is_link_local(), address, Self { address, netmask }))
            })
            .collect::<Vec<_>>();

        candidates.sort_unstable_by_key(|&(virtual_device, link_local, address, _)| {
            (virtual_device, link_local, address)
        });

        if let Some((_, _, _, lan)) = candidates.into_iter().next() {
            Ok(lan)
        } else if let Some(address) = requested {
            bail!("{address} is not an active private, link-local or loopback IPv4 address")
        } else {
            bail!("No active LAN address found. Pass --bind with your computer's local IPv4 address")
        }
    }

    /// Return the selected interface address.
    pub fn address(self) -> Ipv4Addr {
        self.address
    }

    /// Allow viewers on the selected subnet, but not routed traffic from another subnet.
    pub fn allows_peer(self, peer: IpAddr) -> bool {
        let IpAddr::V4(peer) = peer else {
            return false;
        };
        let mask = u32::from(self.netmask);
        is_local(peer)
            && peer.is_loopback() == self.address.is_loopback()
            && u32::from(peer) & mask == u32::from(self.address) & mask
    }
}

fn is_local(address: Ipv4Addr) -> bool {
    address.is_private() || address.is_link_local() || address.is_loopback()
}
