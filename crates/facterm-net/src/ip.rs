//! IP helpers for the UI: subnet calculator and address classification.

use crate::{NetError, Report, Result};
use serde::Serialize;
use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Address category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AddressClass {
    Unspecified,
    Loopback,
    /// RFC 1918 (10/8, 172.16/12, 192.168/16).
    Private,
    /// RFC 6598 shared address space 100.64/10.
    Cgnat,
    /// 169.254/16, fe80::/10.
    LinkLocal,
    Multicast,
    /// 192.0.2/24, 198.51.100/24, 203.0.113/24, 2001:db8::/32, 3fff::/20.
    Documentation,
    /// 198.18/15 (RFC 2544).
    Benchmarking,
    /// 255.255.255.255.
    Broadcast,
    /// fc00::/7 (RFC 4193).
    UniqueLocal,
    /// 240/4, 0/8, 192.0.0/24 and other special-purpose blocks.
    Reserved,
    Global,
}

impl AddressClass {
    pub fn label(self) -> &'static str {
        match self {
            AddressClass::Unspecified => "unspecified",
            AddressClass::Loopback => "loopback",
            AddressClass::Private => "private (RFC 1918)",
            AddressClass::Cgnat => "shared / CGNAT (RFC 6598)",
            AddressClass::LinkLocal => "link-local",
            AddressClass::Multicast => "multicast",
            AddressClass::Documentation => "documentation",
            AddressClass::Benchmarking => "benchmarking (RFC 2544)",
            AddressClass::Broadcast => "limited broadcast",
            AddressClass::UniqueLocal => "unique local (ULA, RFC 4193)",
            AddressClass::Reserved => "reserved / special purpose",
            AddressClass::Global => "global unicast",
        }
    }
}

/// Classify an address.
pub fn classify(ip: IpAddr) -> AddressClass {
    match ip {
        IpAddr::V4(v4) => classify_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return classify_v4(v4);
            }
            let s = v6.segments();
            if v6.is_unspecified() {
                AddressClass::Unspecified
            } else if v6.is_loopback() {
                AddressClass::Loopback
            } else if s[0] & 0xFF00 == 0xFF00 {
                AddressClass::Multicast
            } else if s[0] & 0xFFC0 == 0xFE80 {
                AddressClass::LinkLocal
            } else if s[0] & 0xFE00 == 0xFC00 {
                AddressClass::UniqueLocal
            } else if (s[0] == 0x2001 && s[1] == 0x0DB8) || s[0] & 0xFFF0 == 0x3FF0 {
                AddressClass::Documentation
            } else if s[0] & 0xE000 == 0x2000 {
                AddressClass::Global
            } else {
                AddressClass::Reserved
            }
        }
    }
}

fn classify_v4(ip: Ipv4Addr) -> AddressClass {
    let o = ip.octets();
    if ip.is_unspecified() {
        AddressClass::Unspecified
    } else if o[0] == 127 {
        AddressClass::Loopback
    } else if ip.is_broadcast() {
        AddressClass::Broadcast
    } else if o[0] == 10
        || (o[0] == 172 && (16..=31).contains(&o[1]))
        || (o[0] == 192 && o[1] == 168)
    {
        AddressClass::Private
    } else if o[0] == 100 && (64..=127).contains(&o[1]) {
        AddressClass::Cgnat
    } else if o[0] == 169 && o[1] == 254 {
        AddressClass::LinkLocal
    } else if (224..=239).contains(&o[0]) {
        AddressClass::Multicast
    } else if (o[0] == 192 && o[1] == 0 && o[2] == 2)
        || (o[0] == 198 && o[1] == 51 && o[2] == 100)
        || (o[0] == 203 && o[1] == 0 && o[2] == 113)
    {
        AddressClass::Documentation
    } else if o[0] == 198 && (o[1] == 18 || o[1] == 19) {
        AddressClass::Benchmarking
    } else if o[0] == 0 || o[0] >= 240 || (o[0] == 192 && o[1] == 0 && o[2] == 0) {
        AddressClass::Reserved
    } else {
        AddressClass::Global
    }
}

/// Subnet calculation result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SubnetInfo {
    pub address: IpAddr,
    pub prefix: u8,
    pub network: IpAddr,
    /// IPv4 only (IPv6 has no broadcast).
    pub broadcast: Option<IpAddr>,
    pub first_host: IpAddr,
    pub last_host: IpAddr,
    pub netmask: IpAddr,
    pub wildcard: IpAddr,
    /// Total addresses in the block (decimal string: may exceed u128 for ::/0).
    pub total_addresses: String,
    /// Usable hosts (IPv4: total - 2, except /31 = 2 and /32 = 1;
    /// IPv6: all addresses).
    pub usable_hosts: String,
    pub class: AddressClass,
}

impl SubnetInfo {
    /// Whether `ip` lies inside this subnet.
    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.network, ip) {
            (IpAddr::V4(n), IpAddr::V4(i)) => {
                let m = mask_v4(self.prefix);
                u32::from(i) & m == u32::from(n)
            }
            (IpAddr::V6(n), IpAddr::V6(i)) => {
                let m = mask_v6(self.prefix);
                u128::from(i) & m == u128::from(n)
            }
            _ => false,
        }
    }
}

impl Report for SubnetInfo {
    fn to_text(&self) -> String {
        let mut s = String::new();
        let _ = writeln!(s, "Address:     {}/{}", self.address, self.prefix);
        let _ = writeln!(s, "Class:       {}", self.class.label());
        let _ = writeln!(s, "Network:     {}/{}", self.network, self.prefix);
        if let Some(b) = self.broadcast {
            let _ = writeln!(s, "Broadcast:   {b}");
        }
        let _ = writeln!(s, "First host:  {}", self.first_host);
        let _ = writeln!(s, "Last host:   {}", self.last_host);
        let _ = writeln!(s, "Netmask:     {}", self.netmask);
        let _ = writeln!(s, "Wildcard:    {}", self.wildcard);
        let _ = writeln!(s, "Addresses:   {}", self.total_addresses);
        let _ = writeln!(s, "Usable:      {}", self.usable_hosts);
        s
    }
}

fn mask_v4(prefix: u8) -> u32 {
    if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - u32::from(prefix))
    }
}

fn mask_v6(prefix: u8) -> u128 {
    if prefix == 0 {
        0
    } else {
        u128::MAX << (128 - u32::from(prefix))
    }
}

/// Prefix length of a contiguous IPv4 netmask (`255.255.255.0` -> 24).
pub fn netmask_to_prefix(mask: Ipv4Addr) -> Option<u8> {
    let m = u32::from(mask);
    let p = m.leading_ones();
    (m.checked_shl(p).unwrap_or(0) == 0).then_some(p as u8)
}

/// Compute a subnet. Accepts `10.1.2.3/24`, `10.1.2.3 255.255.255.0`,
/// `10.1.2.3/255.255.255.0`, `2001:db8::1/64` or a bare address (/32, /128).
pub fn subnet(input: &str) -> Result<SubnetInfo> {
    let input = input.trim();
    let (addr_s, pfx_s) = match input.split_once(['/', ' ']) {
        Some((a, p)) => (a.trim(), Some(p.trim())),
        None => (input, None),
    };
    let address: IpAddr = addr_s
        .parse()
        .map_err(|_| NetError::InvalidInput(format!("{addr_s:?} is not an IP address")))?;
    let max = if address.is_ipv4() { 32 } else { 128 };
    let prefix: u8 = match pfx_s {
        None => max,
        Some(p) => {
            if let Ok(n) = p.parse::<u8>() {
                n
            } else if let (true, Ok(m)) = (address.is_ipv4(), p.parse::<Ipv4Addr>()) {
                netmask_to_prefix(m).ok_or_else(|| {
                    NetError::InvalidInput(format!("{p} is not a contiguous netmask"))
                })?
            } else {
                return Err(NetError::InvalidInput(format!("bad prefix {p:?}")));
            }
        }
    };
    if prefix > max {
        return Err(NetError::InvalidInput(format!(
            "prefix /{prefix} is larger than /{max}"
        )));
    }
    Ok(match address {
        IpAddr::V4(a) => {
            let m = mask_v4(prefix);
            let net = u32::from(a) & m;
            let bc = net | !m;
            let total: u64 = 1u64 << (32 - u32::from(prefix));
            let (first, last, usable) = match prefix {
                32 => (net, net, 1),
                31 => (net, bc, 2),
                _ => (net + 1, bc - 1, total - 2),
            };
            SubnetInfo {
                address,
                prefix,
                network: IpAddr::V4(net.into()),
                broadcast: (prefix < 31).then_some(IpAddr::V4(bc.into())),
                first_host: IpAddr::V4(first.into()),
                last_host: IpAddr::V4(last.into()),
                netmask: IpAddr::V4(m.into()),
                wildcard: IpAddr::V4((!m).into()),
                total_addresses: total.to_string(),
                usable_hosts: usable.to_string(),
                class: classify(address),
            }
        }
        IpAddr::V6(a) => {
            let m = mask_v6(prefix);
            let net = u128::from(a) & m;
            let last = net | !m;
            let total = if prefix == 0 {
                "340282366920938463463374607431768211456".to_string()
            } else {
                (1u128 << (128 - u32::from(prefix))).to_string()
            };
            SubnetInfo {
                address,
                prefix,
                network: IpAddr::V6(Ipv6Addr::from(net)),
                broadcast: None,
                first_host: IpAddr::V6(Ipv6Addr::from(net)),
                last_host: IpAddr::V6(Ipv6Addr::from(last)),
                netmask: IpAddr::V6(Ipv6Addr::from(m)),
                wildcard: IpAddr::V6(Ipv6Addr::from(!m)),
                usable_hosts: total.clone(),
                total_addresses: total,
                class: classify(address),
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn v4_subnets() {
        let s = subnet("192.168.10.77/26").unwrap();
        assert_eq!(s.network, ip("192.168.10.64"));
        assert_eq!(s.broadcast, Some(ip("192.168.10.127")));
        assert_eq!(s.first_host, ip("192.168.10.65"));
        assert_eq!(s.last_host, ip("192.168.10.126"));
        assert_eq!(s.netmask, ip("255.255.255.192"));
        assert_eq!(s.wildcard, ip("0.0.0.63"));
        assert_eq!(s.total_addresses, "64");
        assert_eq!(s.usable_hosts, "62");
        assert_eq!(s.class, AddressClass::Private);
        assert!(s.contains(ip("192.168.10.100")));
        assert!(!s.contains(ip("192.168.10.128")));
        assert!(!s.contains(ip("::1")));

        let s = subnet("10.0.0.5 255.255.255.0").unwrap();
        assert_eq!(s.prefix, 24);
        let s = subnet("10.0.0.5/255.255.0.0").unwrap();
        assert_eq!(s.prefix, 16);
        assert!(subnet("10.0.0.5/255.0.255.0").is_err());
        assert!(subnet("10.0.0.5/33").is_err());
        assert!(subnet("nope/24").is_err());

        let s = subnet("10.0.0.1/31").unwrap();
        assert_eq!(s.usable_hosts, "2");
        assert_eq!(s.first_host, ip("10.0.0.0"));
        assert_eq!(s.last_host, ip("10.0.0.1"));
        assert_eq!(s.broadcast, None);
        let s = subnet("10.0.0.1").unwrap();
        assert_eq!(s.prefix, 32);
        assert_eq!(s.usable_hosts, "1");
        let s = subnet("1.2.3.4/0").unwrap();
        assert_eq!(s.total_addresses, "4294967296");
        assert_eq!(s.netmask, ip("0.0.0.0"));
        assert!(s.contains(ip("255.1.1.1")));
    }

    #[test]
    fn v6_subnets() {
        let s = subnet("2001:db8:abcd:12::1/64").unwrap();
        assert_eq!(s.network, ip("2001:db8:abcd:12::"));
        assert_eq!(s.last_host, ip("2001:db8:abcd:12:ffff:ffff:ffff:ffff"));
        assert_eq!(s.netmask, ip("ffff:ffff:ffff:ffff::"));
        assert_eq!(s.total_addresses, "18446744073709551616");
        assert_eq!(s.class, AddressClass::Documentation);
        assert!(s.contains(ip("2001:db8:abcd:12:1::")));
        assert!(!s.contains(ip("2001:db8:abcd:13::")));
        assert_eq!(subnet("::/0").unwrap().total_addresses.len(), 39);
        assert_eq!(subnet("::1").unwrap().prefix, 128);
        assert!(subnet("::1/129").is_err());
    }

    #[test]
    fn classification() {
        let c = |s: &str| classify(ip(s));
        assert_eq!(c("10.1.1.1"), AddressClass::Private);
        assert_eq!(c("172.31.0.1"), AddressClass::Private);
        assert_eq!(c("172.32.0.1"), AddressClass::Global);
        assert_eq!(c("100.64.0.1"), AddressClass::Cgnat);
        assert_eq!(c("100.128.0.1"), AddressClass::Global);
        assert_eq!(c("169.254.1.1"), AddressClass::LinkLocal);
        assert_eq!(c("127.0.0.1"), AddressClass::Loopback);
        assert_eq!(c("224.0.0.5"), AddressClass::Multicast);
        assert_eq!(c("203.0.113.9"), AddressClass::Documentation);
        assert_eq!(c("198.18.0.1"), AddressClass::Benchmarking);
        assert_eq!(c("255.255.255.255"), AddressClass::Broadcast);
        assert_eq!(c("240.0.0.1"), AddressClass::Reserved);
        assert_eq!(c("8.8.8.8"), AddressClass::Global);
        assert_eq!(c("0.0.0.0"), AddressClass::Unspecified);
        assert_eq!(c("::"), AddressClass::Unspecified);
        assert_eq!(c("::1"), AddressClass::Loopback);
        assert_eq!(c("fe80::1"), AddressClass::LinkLocal);
        assert_eq!(c("fd12:3456::1"), AddressClass::UniqueLocal);
        assert_eq!(c("ff02::1"), AddressClass::Multicast);
        assert_eq!(c("2001:db8::1"), AddressClass::Documentation);
        assert_eq!(c("2606:4700::1111"), AddressClass::Global);
        assert_eq!(c("::ffff:192.168.1.1"), AddressClass::Private);
        assert_eq!(c("64:ff9b::1"), AddressClass::Reserved);
    }

    #[test]
    fn netmask() {
        assert_eq!(
            netmask_to_prefix("255.255.255.0".parse().unwrap()),
            Some(24)
        );
        assert_eq!(netmask_to_prefix("0.0.0.0".parse().unwrap()), Some(0));
        assert_eq!(
            netmask_to_prefix("255.255.255.255".parse().unwrap()),
            Some(32)
        );
        assert_eq!(netmask_to_prefix("255.0.255.0".parse().unwrap()), None);
    }
}
