//! Network interfaces.
//!
//! * Unix: `getifaddrs(3)` through libc. MAC from `AF_PACKET` (Linux) or
//!   `AF_LINK` (macOS); MTU from `/sys/class/net/<if>/mtu` (Linux) or the
//!   `if_data` of the `AF_LINK` entry (macOS). Other BSDs: no MAC/MTU.
//! * Windows: PowerShell `Get-NetAdapter` + `Get-NetIPAddress` as JSON.

use super::{jnum, json_items, jstr, normalize_mac};
use crate::{NetError, Report, Result};
use serde::Serialize;
use std::fmt::Write as _;
use std::net::IpAddr;

/// Address with prefix length.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IfAddr {
    pub address: IpAddr,
    pub prefix: u8,
}

/// One interface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Interface {
    pub name: String,
    pub mac: Option<String>,
    pub ipv4: Vec<IfAddr>,
    pub ipv6: Vec<IfAddr>,
    pub mtu: Option<u32>,
    pub up: bool,
    pub loopback: bool,
}

impl Interface {
    fn new(name: &str) -> Self {
        Interface {
            name: name.to_string(),
            mac: None,
            ipv4: Vec::new(),
            ipv6: Vec::new(),
            mtu: None,
            up: false,
            loopback: false,
        }
    }

    fn add(&mut self, a: IfAddr) {
        let v = if a.address.is_ipv4() {
            &mut self.ipv4
        } else {
            &mut self.ipv6
        };
        if !v.contains(&a) {
            v.push(a);
        }
    }
}

/// Result of [`interfaces`].
#[derive(Debug, Clone, Serialize)]
pub struct InterfaceList {
    pub interfaces: Vec<Interface>,
}

impl Report for InterfaceList {
    fn to_text(&self) -> String {
        let mut s = String::new();
        for i in &self.interfaces {
            let _ = writeln!(
                s,
                "{}: {}{}{}",
                i.name,
                if i.up { "UP" } else { "DOWN" },
                if i.loopback { " LOOPBACK" } else { "" },
                i.mtu.map(|m| format!(" mtu {m}")).unwrap_or_default()
            );
            if let Some(m) = &i.mac {
                let _ = writeln!(s, "    ether {m}");
            }
            for a in i.ipv4.iter().chain(i.ipv6.iter()) {
                let _ = writeln!(
                    s,
                    "    {} {}/{}",
                    if a.address.is_ipv4() {
                        "inet "
                    } else {
                        "inet6"
                    },
                    a.address,
                    a.prefix
                );
            }
        }
        s
    }
}

/// List the interfaces of this machine.
pub async fn interfaces() -> Result<InterfaceList> {
    platform()
        .await
        .map(|interfaces| InterfaceList { interfaces })
}

#[cfg(unix)]
async fn platform() -> Result<Vec<Interface>> {
    tokio::task::spawn_blocking(unix::list)
        .await
        .map_err(|e| NetError::Io(e.to_string()))?
}

#[cfg(windows)]
async fn platform() -> Result<Vec<Interface>> {
    let adapters = super::powershell(
        "Get-NetAdapter | Select-Object Name,InterfaceIndex,MacAddress,Status,MtuSize | ConvertTo-Json -Compress",
    )
    .await?;
    let addrs = super::powershell(
        "Get-NetIPAddress | Select-Object InterfaceIndex,InterfaceAlias,IPAddress,PrefixLength | ConvertTo-Json -Compress",
    )
    .await?;
    parse_windows_interfaces(&adapters, &addrs)
}

#[cfg(not(any(unix, windows)))]
async fn platform() -> Result<Vec<Interface>> {
    Err(NetError::Unsupported("interfaces on this platform".into()))
}

/// Merge the PowerShell `Get-NetAdapter` and `Get-NetIPAddress` JSON.
pub fn parse_windows_interfaces(
    adapters_json: &str,
    addresses_json: &str,
) -> Result<Vec<Interface>> {
    let mut out: Vec<(Option<u32>, Interface)> = Vec::new();
    for a in json_items(adapters_json)? {
        let Some(name) = jstr(&a, "Name") else {
            continue;
        };
        let mut i = Interface::new(&name);
        i.mac = jstr(&a, "MacAddress").and_then(|m| normalize_mac(&m));
        i.up = jstr(&a, "Status")
            .map(|s| s.eq_ignore_ascii_case("up"))
            .unwrap_or(false);
        i.mtu = jnum(&a, "MtuSize");
        out.push((jnum(&a, "InterfaceIndex"), i));
    }
    for a in json_items(addresses_json)? {
        let Some(ip_s) = jstr(&a, "IPAddress") else {
            continue;
        };
        let ip_s = ip_s.split('%').next().unwrap_or("");
        let Ok(ip) = ip_s.parse::<IpAddr>() else {
            continue;
        };
        let prefix = jnum(&a, "PrefixLength")
            .and_then(|p| u8::try_from(p).ok())
            .unwrap_or(0);
        let idx = jnum(&a, "InterfaceIndex");
        let alias = jstr(&a, "InterfaceAlias").unwrap_or_else(|| format!("if{}", idx.unwrap_or(0)));
        let pos = out
            .iter()
            .position(|(i, n)| (idx.is_some() && *i == idx) || n.name == alias);
        let entry = match pos {
            Some(p) => &mut out[p].1,
            None => {
                // Not a physical adapter (e.g. the loopback pseudo-interface).
                let mut i = Interface::new(&alias);
                i.up = true;
                i.loopback = ip.is_loopback();
                out.push((idx, i));
                &mut out
                    .last_mut()
                    .ok_or_else(|| NetError::Protocol("internal".into()))?
                    .1
            }
        };
        entry.add(IfAddr {
            address: ip,
            prefix,
        });
    }
    Ok(out.into_iter().map(|(_, i)| i).collect())
}

#[cfg(unix)]
mod unix {
    use super::{IfAddr, Interface};
    use crate::Result;
    use std::ffi::CStr;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    fn prefix_of(bytes: &[u8]) -> u8 {
        bytes.iter().map(|b| b.count_ones()).sum::<u32>() as u8
    }

    pub(super) fn list() -> Result<Vec<Interface>> {
        let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
        // SAFETY: getifaddrs writes a valid list pointer on success.
        if unsafe { libc::getifaddrs(&mut ifap) } != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let mut out: Vec<Interface> = Vec::new();
        let mut cur = ifap;
        while !cur.is_null() {
            // SAFETY: `cur` is a node of the list returned by getifaddrs,
            // valid until freeifaddrs below.
            let ifa = unsafe { &*cur };
            cur = ifa.ifa_next;
            if ifa.ifa_name.is_null() {
                continue;
            }
            // SAFETY: ifa_name is a NUL-terminated C string.
            let name = unsafe { CStr::from_ptr(ifa.ifa_name) }
                .to_string_lossy()
                .into_owned();
            let idx = match out.iter().position(|i| i.name == name) {
                Some(p) => p,
                None => {
                    out.push(Interface::new(&name));
                    out.len() - 1
                }
            };
            let entry = &mut out[idx];
            let flags = ifa.ifa_flags as libc::c_int;
            entry.up = flags & libc::IFF_UP != 0;
            entry.loopback = flags & libc::IFF_LOOPBACK != 0;
            if ifa.ifa_addr.is_null() {
                continue;
            }
            // SAFETY: ifa_addr points to a sockaddr whose real type is
            // given by sa_family; each cast below matches that family.
            unsafe {
                let family = i32::from((*ifa.ifa_addr).sa_family);
                if family == libc::AF_INET {
                    let sin = &*(ifa.ifa_addr as *const libc::sockaddr_in);
                    let ip = Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
                    let prefix = if ifa.ifa_netmask.is_null() {
                        32
                    } else {
                        let m = &*(ifa.ifa_netmask as *const libc::sockaddr_in);
                        prefix_of(&m.sin_addr.s_addr.to_ne_bytes())
                    };
                    entry.add(IfAddr {
                        address: IpAddr::V4(ip),
                        prefix,
                    });
                } else if family == libc::AF_INET6 {
                    let sin6 = &*(ifa.ifa_addr as *const libc::sockaddr_in6);
                    let ip = Ipv6Addr::from(sin6.sin6_addr.s6_addr);
                    let prefix = if ifa.ifa_netmask.is_null() {
                        128
                    } else {
                        let m = &*(ifa.ifa_netmask as *const libc::sockaddr_in6);
                        prefix_of(&m.sin6_addr.s6_addr)
                    };
                    entry.add(IfAddr {
                        address: IpAddr::V6(ip),
                        prefix,
                    });
                } else {
                    link_layer(entry, ifa);
                }
            }
        }
        // SAFETY: ifap came from getifaddrs and is freed exactly once.
        unsafe { libc::freeifaddrs(ifap) };
        #[cfg(any(target_os = "linux", target_os = "android"))]
        for i in &mut out {
            if let Ok(s) = std::fs::read_to_string(format!("/sys/class/net/{}/mtu", i.name)) {
                i.mtu = s.trim().parse().ok();
            }
        }
        Ok(out)
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    unsafe fn link_layer(entry: &mut Interface, ifa: &libc::ifaddrs) {
        // SAFETY (caller): ifa_addr is non-null.
        unsafe {
            if i32::from((*ifa.ifa_addr).sa_family) == libc::AF_PACKET {
                let sll = &*(ifa.ifa_addr as *const libc::sockaddr_ll);
                let n = usize::from(sll.sll_halen).min(sll.sll_addr.len());
                if n == 6 {
                    let m: Vec<String> = sll.sll_addr[..6]
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect();
                    entry.mac = super::normalize_mac(&m.join(":"));
                }
            }
        }
    }

    #[cfg(target_vendor = "apple")]
    unsafe fn link_layer(entry: &mut Interface, ifa: &libc::ifaddrs) {
        // SAFETY (caller): ifa_addr is non-null; for AF_LINK it is a
        // sockaddr_dl whose sdl_data holds the name then the address, and
        // ifa_data (when non-null) points to an `if_data`.
        unsafe {
            if i32::from((*ifa.ifa_addr).sa_family) != libc::AF_LINK {
                return;
            }
            let sdl = ifa.ifa_addr as *const libc::sockaddr_dl;
            let nlen = usize::from((*sdl).sdl_nlen);
            let alen = usize::from((*sdl).sdl_alen);
            let total = usize::from((*sdl).sdl_len);
            let data_off = std::mem::offset_of!(libc::sockaddr_dl, sdl_data);
            if alen == 6 && data_off + nlen + alen <= total {
                let base = (*sdl).sdl_data.as_ptr() as *const u8;
                let mac = std::slice::from_raw_parts(base.add(nlen), 6);
                let m: Vec<String> = mac.iter().map(|b| format!("{b:02x}")).collect();
                entry.mac = super::normalize_mac(&m.join(":"));
            }
            if !ifa.ifa_data.is_null() {
                let d = &*(ifa.ifa_data as *const libc::if_data);
                entry.mtu = Some(d.ifi_mtu);
            }
        }
    }

    #[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
    unsafe fn link_layer(_entry: &mut Interface, _ifa: &libc::ifaddrs) {}
}
