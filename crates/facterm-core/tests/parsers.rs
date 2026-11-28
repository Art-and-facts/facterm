use facterm_core::parsers::{IfaceStatus, parse_ai_reply, quick_parse};

const CISCO: &str = "Cisco IOS Software, C2960 Software\r\n\
core-sw#show ip interface brief\n\
Interface              IP-Address      OK? Method Status                Protocol\n\
Vlan1                  10.0.0.2        YES manual up                    up\n\
GigabitEthernet0/1     unassigned      YES unset  administratively down down\n\
GigabitEthernet0/2     unassigned      YES unset  down                  down\n\
core-sw#";

#[test]
fn cisco_ip_int_brief() {
    let a = quick_parse(CISCO).unwrap();
    assert_eq!(
        (a.vendor.as_str(), a.hostname.as_str()),
        ("Cisco", "core-sw")
    );
    assert_eq!(a.interfaces.len(), 3);
    assert_eq!(a.interfaces[0].ip.as_deref(), Some("10.0.0.2"));
    assert_eq!(a.interfaces[0].status, IfaceStatus::Up);
    assert_eq!(a.interfaces[1].status, IfaceStatus::AdminDown);
    assert_eq!(a.interfaces[1].ip, None);
    assert_eq!(a.interfaces[2].status, IfaceStatus::Down);
    assert!(a.notes.is_empty());
}

#[test]
fn juniper_terse() {
    let b = "--- JUNOS 21.4R3\nInterface               Admin Link Proto    Local                 Remote\nge-0/0/0                up    up\nge-0/0/0.0              up    up   inet     10.1.1.1/24\nge-0/0/1                down  down\nuser@mx1> ";
    let a = quick_parse(b).unwrap();
    assert_eq!(a.vendor, "Juniper");
    let st: Vec<_> = a
        .interfaces
        .iter()
        .map(|i| (i.name.as_str(), i.status, i.ip.clone()))
        .collect();
    assert_eq!(
        st[1],
        ("ge-0/0/0.0", IfaceStatus::Up, Some("10.1.1.1".into()))
    );
    assert_eq!(st[2].1, IfaceStatus::AdminDown);
}

#[test]
fn vendor_detection() {
    for (text, v) in [
        ("Huawei Versatile Routing Platform Software", "Huawei"),
        ("Arista Networks EOS", "Arista"),
        ("MikroTik RouterOS 7.12", "MikroTik"),
        ("FortiOS v7.2", "Fortinet"),
    ] {
        assert_eq!(quick_parse(text).unwrap().vendor, v);
    }
}

#[test]
fn linux_prompt_not_device() {
    assert!(quick_parse("total 0\nwss@laptop:~$ ").is_none());
    assert!(quick_parse("root@host:~# ").is_none());
    assert!(quick_parse("").is_none());
}

#[test]
fn prompt_without_table_note() {
    let a = quick_parse("some output\nrtr1>").unwrap();
    assert_eq!(a.hostname, "rtr1");
    assert!(a.notes[0].starts_with("Recognized a device prompt but no supported interface table"));
}

#[test]
fn ai_reply_fenced_and_bare() {
    let j = r#"{"vendor":"Cisco","model":"C9300","osVersion":"17.6","hostname":"sw1","interfaces":[{"name":"Gi1/0/1","status":"up","ipAddress":"10.0.0.1","description":"uplink"}],"neighbors":[{"localPort":"Gi1/0/1","remoteDevice":"core","remotePort":"Te1/1"}],"notes":["ok"]}"#;
    let fenced = format!("Here you go:\n```json\n{j}\n```\nthanks");
    for t in [fenced.as_str(), j, &format!("prefix {j} suffix")] {
        let a = parse_ai_reply(t).unwrap();
        assert_eq!(
            (a.vendor.as_str(), a.model.as_str(), a.neighbors.len()),
            ("Cisco", "C9300", 1)
        );
    }
}

#[test]
fn ai_reply_coercion() {
    let a = parse_ai_reply(r#"{"interfaces":[{"name":"x","status":"weird","ipAddress":"","description":null}],"notes":[1,"n"]}"#).unwrap();
    assert_eq!(
        (a.vendor.as_str(), a.hostname.as_str()),
        ("unknown", "unknown")
    );
    assert_eq!(a.interfaces[0].status, IfaceStatus::Unknown);
    assert_eq!(a.interfaces[0].ip, None);
    assert_eq!(a.notes, vec!["1", "n"]);
}

#[test]
fn ai_reply_invalid_json_message() {
    assert_eq!(
        parse_ai_reply("no json here").unwrap_err(),
        "The AI response was not valid JSON. Try again."
    );
    assert!(parse_ai_reply("{broken").is_err());
}
