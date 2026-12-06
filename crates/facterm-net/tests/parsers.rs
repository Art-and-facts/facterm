//! Command-output parsers against captured samples (tests/fixtures).

use facterm_net::Report;
use facterm_net::sysnet::*;

fn fx(path: &str) -> String {
    let p = format!("{}/tests/fixtures/{path}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

#[test]
fn ping_linux() {
    let s = parse_ping_summary(&fx("ping/linux_iputils.txt")).unwrap();
    assert_eq!((s.transmitted, s.received), (4, 3));
    assert_eq!(s.loss_percent, 25.0);
    assert_eq!(s.min_ms, Some(11.812));
    assert_eq!(s.avg_ms, Some(12.433));
    assert_eq!(s.max_ms, Some(13.401));
}

#[test]
fn ping_linux_all_lost() {
    let s = parse_ping_summary(&fx("ping/linux_all_lost.txt")).unwrap();
    assert_eq!((s.transmitted, s.received), (3, 0));
    assert_eq!(s.loss_percent, 100.0);
    assert_eq!(s.min_ms, None);
}

#[test]
fn ping_macos() {
    let s = parse_ping_summary(&fx("ping/macos.txt")).unwrap();
    assert_eq!((s.transmitted, s.received), (3, 3));
    assert_eq!(s.loss_percent, 0.0);
    assert_eq!(s.min_ms, Some(10.512));
    assert_eq!(s.max_ms, Some(12.073));
}

#[test]
fn ping_windows() {
    let s = parse_ping_summary(&fx("ping/windows.txt")).unwrap();
    assert_eq!((s.transmitted, s.received), (4, 3));
    assert_eq!(s.loss_percent, 25.0);
    assert_eq!(
        (s.min_ms, s.avg_ms, s.max_ms),
        (Some(10.0), Some(11.0), Some(12.0))
    );
}

#[test]
fn ping_localised_falls_back_to_raw() {
    assert!(parse_ping_summary(&fx("ping/windows_french.txt")).is_none());
    assert!(parse_ping_summary("").is_none());
}

#[test]
fn ping_command_lines() {
    let (p, a) = ping_args(Os::Linux, "192.0.2.1", 4, true);
    assert_eq!(p, "ping");
    assert_eq!(a, ["-6", "-n", "-c", "4", "192.0.2.1"]);
    let (p, a) = ping_args(Os::MacOs, "2001:db8::1", 2, true);
    assert_eq!(p, "ping6");
    assert_eq!(a.last().unwrap(), "2001:db8::1");
    let (p, a) = ping_args(Os::Windows, "example.com", 3, false);
    assert_eq!(p, "ping");
    assert_eq!(a, ["-n", "3", "example.com"]);
}

#[test]
fn traceroute_unix() {
    let h = parse_traceroute(&fx("traceroute/unix.txt"));
    assert_eq!(h.len(), 5);
    assert_eq!(h[0].address.as_deref(), Some("192.168.1.1"));
    assert_eq!(h[0].rtts_ms, vec![Some(0.812)]);
    assert_eq!(h[1].address, None);
    assert_eq!(h[1].rtts_ms, vec![None]);
    assert_eq!(h[3].notes, vec!["!H".to_string()]);
    assert_eq!(h[4].hop, 5);
    assert_eq!(h[4].address.as_deref(), Some("198.51.100.7"));
}

#[test]
fn traceroute_unix6() {
    let h = parse_traceroute(&fx("traceroute/unix6.txt"));
    assert_eq!(h.len(), 3);
    assert_eq!(h[0].address.as_deref(), Some("2001:db8:1::1"));
    assert_eq!(h[2].rtts_ms, vec![Some(15.88)]);
}

#[test]
fn traceroute_windows() {
    let h = parse_traceroute(&fx("traceroute/windows.txt"));
    assert_eq!(h.len(), 4);
    assert_eq!(h[0].rtts_ms, vec![Some(1.0), Some(1.0), Some(1.0)]);
    assert_eq!(h[0].address.as_deref(), Some("192.168.1.1"));
    assert_eq!(h[1].rtts_ms, vec![None, None, None]);
    assert_eq!(h[1].notes, vec!["Request timed out.".to_string()]);
    assert_eq!(h[2].rtts_ms, vec![Some(8.0), Some(7.0), Some(9.0)]);
    assert_eq!(h[3].address.as_deref(), Some("198.51.100.7"));
}

#[test]
fn traceroute_command_lines() {
    let (p, a) = traceroute_args(Os::Linux, "h.example", true, 20);
    assert_eq!(p, "traceroute");
    assert_eq!(
        a,
        ["-6", "-n", "-q", "1", "-w", "2", "-m", "20", "h.example"]
    );
    assert_eq!(traceroute_args(Os::MacOs, "h", true, 5).0, "traceroute6");
    let (p, a) = traceroute_args(Os::Windows, "h", false, 30);
    assert_eq!(p, "tracert");
    assert_eq!(a, ["-d", "-h", "30", "-w", "2000", "-4", "h"]);
}

#[test]
fn mtu_command_lines() {
    let (p, a) = mtu_ping_args(Os::Linux, "192.0.2.1", 1472, false).unwrap();
    assert_eq!(p, "ping");
    assert_eq!(
        a,
        [
            "-M",
            "do",
            "-s",
            "1472",
            "-c",
            "1",
            "-W",
            "1",
            "-n",
            "192.0.2.1"
        ]
    );
    let (_, a) = mtu_ping_args(Os::Linux, "2001:db8::1", 1452, true).unwrap();
    assert_eq!(a[0], "-6");
    let (p, a) = mtu_ping_args(Os::MacOs, "192.0.2.1", 1000, false).unwrap();
    assert_eq!(p, "ping");
    assert!(a.contains(&"-D".to_string()));
    let (p, _) = mtu_ping_args(Os::MacOs, "2001:db8::1", 1000, true).unwrap();
    assert_eq!(p, "ping6");
    let (_, a) = mtu_ping_args(Os::Windows, "192.0.2.1", 1000, false).unwrap();
    assert_eq!(
        a,
        [
            "-f",
            "-l",
            "1000",
            "-n",
            "1",
            "-w",
            "1000",
            "-4",
            "192.0.2.1"
        ]
    );
    assert!(mtu_ping_args(Os::Windows, "2001:db8::1", 1000, true).is_err());
}

#[test]
fn routes_linux() {
    let mut r = parse_ip_route_json(&fx("routes/linux_ip_route.json"), "inet").unwrap();
    r.extend(parse_ip_route_json(&fx("routes/linux_ip6_route.json"), "inet6").unwrap());
    assert_eq!(r.len(), 7);
    assert_eq!(r[0].destination, "default");
    assert_eq!(r[0].gateway.as_deref(), Some("192.168.1.1"));
    assert_eq!(r[0].interface.as_deref(), Some("eth0"));
    assert_eq!(r[0].metric, Some(100));
    assert_eq!(r[1].flags.as_deref(), Some("proto kernel,linkdown"));
    assert_eq!(r[3].flags.as_deref(), Some("blackhole"));
    assert_eq!(r[6].family, "inet6");
    assert_eq!(r[6].gateway.as_deref(), Some("fe80::1"));
    assert!(parse_ip_route_json("not json", "inet").is_err());
}

#[test]
fn routes_macos() {
    let r = parse_netstat_rn(&fx("routes/macos_netstat_rn.txt"));
    assert_eq!(r.len(), 13);
    assert_eq!(r[0].family, "inet");
    assert_eq!(r[0].destination, "default");
    assert_eq!(r[0].gateway.as_deref(), Some("192.168.1.1"));
    assert_eq!(r[0].interface.as_deref(), Some("en0"));
    assert_eq!(r[0].flags.as_deref(), Some("UGScg"));
    assert_eq!(r[3].gateway, None); // link#11
    let v6: Vec<_> = r.iter().filter(|x| x.family == "inet6").collect();
    assert_eq!(v6.len(), 5);
    assert_eq!(v6[0].gateway.as_deref(), Some("fe80::1%en0"));
}

#[test]
fn routes_windows() {
    let r = parse_windows_routes_json(&fx("routes/windows_get_netroute.json")).unwrap();
    assert_eq!(r.len(), 4);
    assert_eq!(r[0].gateway.as_deref(), Some("192.168.1.1"));
    assert_eq!(r[1].gateway, None);
    assert_eq!(r[2].family, "inet6");
    assert_eq!(r[3].gateway, None);
    assert_eq!(r[1].metric, Some(256));
    let t = RouteTable {
        routes: r,
        raw: String::new(),
        parsed: true,
    };
    assert!(t.to_text().contains("0.0.0.0/0"));
}

#[test]
fn neighbors_linux() {
    let n = parse_ip_neigh_json(&fx("neighbors/linux_ip_neigh.json")).unwrap();
    assert_eq!(n.len(), 3);
    assert_eq!(n[0].mac.as_deref(), Some("00:11:22:33:44:55"));
    assert_eq!(n[0].state.as_deref(), Some("REACHABLE"));
    assert_eq!(n[1].mac, None);
    assert_eq!(n[1].state.as_deref(), Some("FAILED"));
    assert_eq!(n[2].ip, "fe80::1");
}

#[test]
fn neighbors_macos() {
    let a = parse_arp_an(&fx("neighbors/macos_arp_an.txt"));
    assert_eq!(a.len(), 4);
    assert_eq!(a[0].ip, "192.168.1.1");
    assert_eq!(a[0].mac.as_deref(), Some("00:11:22:33:44:55"));
    assert_eq!(a[0].interface.as_deref(), Some("en0"));
    assert_eq!(a[1].mac, None);
    assert_eq!(a[1].state.as_deref(), Some("incomplete"));
    assert_eq!(a[3].state.as_deref(), Some("permanent"));
    let n = parse_ndp_an(&fx("neighbors/macos_ndp_an.txt"));
    assert_eq!(n.len(), 3);
    assert_eq!(n[0].ip, "fe80::1");
    assert_eq!(n[0].state.as_deref(), Some("stale"));
    assert_eq!(n[1].state.as_deref(), Some("reachable"));
    assert_eq!(n[2].mac, None);
    assert_eq!(n[2].state.as_deref(), Some("incomplete"));
}

#[test]
fn neighbors_windows() {
    let n = parse_windows_neighbors_json(&fx("neighbors/windows_get_netneighbor.json")).unwrap();
    assert_eq!(n.len(), 3);
    assert_eq!(n[0].mac.as_deref(), Some("00:11:22:33:44:55"));
    assert_eq!(n[0].state.as_deref(), Some("Reachable"));
    assert_eq!(n[1].ip, "fe80::1");
    assert_eq!(n[2].mac, None);
    let a = parse_arp_windows(&fx("neighbors/windows_arp_a.txt"));
    assert_eq!(a.len(), 2);
    assert_eq!(a[0].interface.as_deref(), Some("192.168.1.20"));
    assert_eq!(a[0].state.as_deref(), Some("dynamic"));
    assert_eq!(a[1].ip, "10.8.0.1");
    assert_eq!(a[1].interface.as_deref(), Some("10.8.0.2"));
}

#[test]
fn interfaces_windows() {
    let i = parse_windows_interfaces(
        &fx("interfaces/windows_get_netadapter.json"),
        &fx("interfaces/windows_get_netipaddress.json"),
    )
    .unwrap();
    assert_eq!(i.len(), 3);
    assert_eq!(i[0].name, "Ethernet");
    assert!(i[0].up);
    assert_eq!(i[0].mac.as_deref(), Some("00:11:22:33:44:66"));
    assert_eq!(i[0].mtu, Some(1500));
    assert_eq!(i[0].ipv4[0].address.to_string(), "192.168.1.20");
    assert_eq!(i[0].ipv4[0].prefix, 24);
    assert_eq!(i[0].ipv6[0].prefix, 64);
    assert!(!i[1].up);
    assert!(i[1].ipv4.is_empty());
    assert!(i[2].loopback);
    assert_eq!(i[2].ipv4[0].prefix, 8);
    // Single object instead of an array (one adapter).
    let one = parse_windows_interfaces(
        r#"{"Name":"Ethernet","InterfaceIndex":3,"MacAddress":"00-11-22-33-44-66","Status":"Up","MtuSize":9000}"#,
        "",
    )
    .unwrap();
    assert_eq!(one.len(), 1);
    assert_eq!(one[0].mtu, Some(9000));
}

#[test]
fn host_validation_blocks_injection() {
    for bad in ["-c 100 x", "a;b", "$(id)", "a b", "x\ny", "`id`", ""] {
        assert!(validate_host(bad).is_err(), "{bad:?} accepted");
    }
}

#[tokio::test]
async fn local_interfaces_have_loopback() {
    // Works without network: every Unix/Windows machine has a loopback.
    let l = interfaces().await.unwrap();
    assert!(
        l.interfaces
            .iter()
            .any(|i| i.loopback || i.ipv4.iter().any(|a| a.address.is_loopback()))
    );
    assert!(!l.to_text().is_empty());
}

#[tokio::test]
async fn sysnet_rejects_bad_arguments() {
    assert!(ping("-oops", 1, false, None).await.is_err());
    assert!(ping("localhost", 0, false, None).await.is_err());
    assert!(traceroute("localhost", false, 0, None).await.is_err());
    assert!(mtu_probe("a b", false).await.is_err());
}

#[tokio::test]
#[ignore = "runs the system ping against the loopback; may need ICMP permission"]
async fn ping_loopback() {
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    let r = ping("127.0.0.1", 2, false, Some(tx)).await.unwrap();
    let mut n = 0;
    while rx.try_recv().is_ok() {
        n += 1;
    }
    assert!(n > 0);
    assert_eq!(r.summary.unwrap().received, 2);
}

#[tokio::test]
#[ignore = "reads the live routing/neighbour tables"]
async fn live_tables() {
    let r = routes().await.unwrap();
    println!("{}", r.to_text());
    let n = neighbors().await.unwrap();
    println!("{}", n.to_text());
}
