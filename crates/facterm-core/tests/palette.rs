use facterm_core::palette::{item_positions, rank, score, score_item, score_positions};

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
    let items = [
        ("Split right", "Cmd+D"),
        ("Local shell", ""),
        ("lab-sw1", "telnet"),
    ];
    assert_eq!(rank("sw", items), vec![2]);
    assert_eq!(rank("", items), vec![0, 1, 2]);
    assert_eq!(rank("l", items)[0], 1);
}

#[test]
fn rank_agrees_with_score_item() {
    let items = [
        ("core-rtr", "admin@10.0.0.1 · Paris"),
        ("Été", "réseau"),
        ("Split right", ""),
        ("x", "core"),
    ];
    for q in ["r", "core", "10.0", "é", "sr", "zz"] {
        let ranked = rank(q, items);
        let scores: Vec<i32> = ranked
            .iter()
            .map(|&i| score_item(q, items[i].0, items[i].1))
            .collect();
        assert!(scores.is_sorted_by(|a, b| a >= b), "{q}: {scores:?}");
        for (i, (l, d)) in items.iter().enumerate() {
            assert_eq!(ranked.contains(&i), score_item(q, l, d) > 0, "{q} in {l}");
        }
    }
}

#[test]
fn positions_of_a_substring_and_a_subsequence() {
    assert_eq!(score_positions("SW", "core-sw1"), (95, vec![5, 6]));
    assert_eq!(score_positions("sr", "Split right").1, vec![0, 6]);
    assert_eq!(score_positions("zz", "core"), (0, vec![]));
    // A subsequence that runs out of text leaves no positions behind.
    assert_eq!(score_positions("cox", "core"), (0, vec![]));
}

#[test]
fn positions_count_chars_of_the_original_text() {
    assert_eq!(score_positions("été", "Réseau ÉTÉ").1, vec![7, 8, 9]);
    assert_eq!(score_positions("y", "x🦀y").1, vec![2]);
    // "İ" lower-cases to two chars but is one position.
    assert_eq!(score_positions("st", "İst").1, vec![1, 2]);
    assert_eq!(score_positions("i", "İst").1, vec![0]);
    assert_eq!(score_positions("οδος", "ΟΔΟΣ 1").1, vec![0, 1, 2, 3]);
}

#[test]
fn item_positions_say_where_the_match_is() {
    assert_eq!(
        item_positions("core", "core-rtr", "core"),
        (vec![0, 1, 2, 3], vec![])
    );
    assert_eq!(
        item_positions("10.0", "core-rtr", "admin@10.0.0.1"),
        (vec![], vec![6, 7, 8, 9])
    );
    // Across both: the space between label and detail belongs to neither.
    assert_eq!(
        item_positions("tr ad", "rtr", "admin"),
        (vec![1, 2], vec![0, 1])
    );
}
