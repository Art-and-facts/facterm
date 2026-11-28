use facterm_core::highlight::{Highlighter, Rule, Scheme};

fn names_at(h: &Highlighter, line: &str) -> Vec<(String, [u8; 3])> {
    h.spans(line)
        .into_iter()
        .map(|(s, e, c)| (line.chars().skip(s).take(e - s).collect(), c))
        .collect()
}

fn has(h: &Highlighter, line: &str, word: &str) -> Option<[u8; 3]> {
    names_at(h, line)
        .into_iter()
        .find(|(w, _)| w == word)
        .map(|(_, c)| c)
}

const RED: [u8; 3] = [0xe5, 0x76, 0x6d];
const GREEN: [u8; 3] = [0x6f, 0xbf, 0x8a];
const CYAN: [u8; 3] = [0x5f, 0xb3, 0xc9];

#[test]
fn default_rules_match_ip_mac_error_ok_time() {
    let h = Highlighter::new(Scheme::Default, &[]).unwrap();
    assert_eq!(has(&h, "ping 10.1.2.3/24 ok", "10.1.2.3/24"), Some(CYAN));
    assert_eq!(
        has(&h, "mac aa:bb:cc:dd:ee:ff", "aa:bb:cc:dd:ee:ff"),
        Some(CYAN)
    );
    assert_eq!(has(&h, "Connection refused", "refused"), Some(RED));
    assert_eq!(has(&h, "service running", "running"), Some(GREEN));
    assert!(has(&h, "at 12:30:45 today", "12:30:45").is_some());
    assert!(h.spans("nothing to see").is_empty());
}

#[test]
fn network_rules_match_interfaces_and_states() {
    let h = Highlighter::new(Scheme::Network, &[]).unwrap();
    assert!(has(&h, "GigabitEthernet0/1 is up", "GigabitEthernet0/1").is_some());
    assert!(has(&h, "Gi1/0/24 notconnect", "Gi1/0/24").is_some());
    assert!(has(&h, "ge-0/0/0.0 up up", "ge-0/0/0.0").is_some());
    assert_eq!(
        has(
            &h,
            "Vlan10 is administratively down",
            "administratively down"
        ),
        Some(RED)
    );
    assert_eq!(has(&h, " 10 permit ip any any", "permit"), Some(GREEN));
    assert_eq!(has(&h, " 20 deny tcp any any", "deny"), Some(RED));
}

#[test]
fn syslog_severity_colours() {
    let h = Highlighter::new(Scheme::Network, &[]).unwrap();
    let crit = has(&h, "%LINK-3-UPDOWN: Interface down", "%LINK-3-UPDOWN").unwrap();
    let warn = has(&h, "%SYS-4-CONFIG_I: x", "%SYS-4-CONFIG_I").unwrap();
    let info = has(&h, "%SYS-5-RESTART: x", "%SYS-5-RESTART").unwrap();
    assert_eq!(crit, RED);
    assert_ne!(warn, crit);
    assert_ne!(info, warn);
}

#[test]
fn user_rules_and_overlap_last_rule_wins() {
    let user = [Rule {
        name: "mine".into(),
        pattern: r"refused".into(),
        color: [1, 2, 3],
        case_insensitive: false,
    }];
    let h = Highlighter::new(Scheme::Default, &user).unwrap();
    assert_eq!(has(&h, "Connection refused", "refused"), Some([1, 2, 3]));
}

#[test]
fn invalid_user_regex_is_error() {
    let bad = [Rule {
        name: "bad".into(),
        pattern: "(unclosed".into(),
        color: [0, 0, 0],
        case_insensitive: false,
    }];
    let e = Highlighter::new(Scheme::Default, &bad).err().unwrap();
    assert!(e.contains("bad"), "{e}");
}

#[test]
fn long_line_skipped() {
    let h = Highlighter::new(Scheme::Default, &[]).unwrap();
    let line = format!("error {}", "x".repeat(500));
    assert!(h.spans(&line).is_empty());
}

#[test]
fn pathological_regex_is_fast() {
    let user = [Rule {
        name: "evil".into(),
        pattern: "(a+)+$".into(),
        color: [9, 9, 9],
        case_insensitive: false,
    }];
    let h = Highlighter::new(Scheme::Default, &user).unwrap();
    let line = format!("{}!", "a".repeat(390));
    let t = std::time::Instant::now();
    for _ in 0..100 {
        let _ = h.spans(&line);
    }
    assert!(t.elapsed() < std::time::Duration::from_secs(1));
}

#[test]
fn spans_are_char_indexed() {
    let h = Highlighter::new(Scheme::Default, &[]).unwrap();
    let s = h.spans("été error");
    assert_eq!(s.len(), 1);
    assert_eq!((s[0].0, s[0].1), (4, 9));
}
