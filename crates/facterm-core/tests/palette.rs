use facterm_core::palette::{rank, score, score_item};

#[test]
fn substring_beats_subsequence() {
    assert!(score("rtr", "core-rtr-1") > score("rtr", "r-t-r"));
}

#[test]
fn prefix_bonus() {
    // Substring at 0: 100 + 20.
    assert_eq!(score("core", "core-sw"), 120);
    assert_eq!(score("sw", "core-sw"), 100 - 5);
}

#[test]
fn word_start_bonus() {
    // "ss" as initials of "split split" beats scattered letters.
    assert!(score("sd", "split down") > score("sd", "isxdx"));
}

#[test]
fn no_match_is_zero() {
    assert_eq!(score("zz", "core"), 0);
    assert_eq!(score("abc", "ab"), 0);
}

#[test]
fn case_insensitive() {
    assert_eq!(score("CORE", "core"), score("core", "core"));
}

#[test]
fn unicode_and_metachar_queries() {
    assert!(score("été", "réseau été") > 0);
    assert_eq!(score("(.*", "anything"), 0);
    assert!(score("[1]", "tab [1]") > 0);
    let _ = score("🦀", "x🦀y");
}

#[test]
fn item_uses_detail_at_80_percent() {
    let s = score_item("10.0", "core-rtr", "admin@10.0.0.1");
    assert!(s > 0 && s < 100);
}

#[test]
fn rank_orders_by_score() {
    let items = vec![
        ("Split right".to_string(), "Cmd+D".to_string()),
        ("Local shell".to_string(), String::new()),
        ("lab-sw1".to_string(), "telnet".to_string()),
    ];
    assert_eq!(rank("sw", &items), vec![2]);
    assert_eq!(rank("", &items), vec![0, 1, 2]);
    assert_eq!(rank("l", &items)[0], 1);
}
