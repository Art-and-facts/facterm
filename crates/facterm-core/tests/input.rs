use facterm_core::input::{MultiExec, Source, route};
use facterm_core::layout::PaneId;
use std::collections::BTreeSet;

const P1: PaneId = PaneId(1);
const P2: PaneId = PaneId(2);
const P3: PaneId = PaneId(3);

fn all_live(_: PaneId) -> bool {
    true
}

fn mx(on: bool, excluded: &[PaneId]) -> MultiExec {
    MultiExec {
        on,
        excluded: excluded.iter().copied().collect::<BTreeSet<_>>(),
    }
}

#[test]
fn off_sends_to_origin_only() {
    assert_eq!(
        route(
            Source::Keyboard,
            P2,
            &[P1, P2, P3],
            &all_live,
            &mx(false, &[])
        ),
        vec![P2]
    );
}

#[test]
fn on_fans_out_keyboard_and_paste() {
    for src in [Source::Keyboard, Source::Paste, Source::MultiExec] {
        assert_eq!(
            route(src, P2, &[P1, P2, P3], &all_live, &mx(true, &[])),
            vec![P2, P1, P3]
        );
    }
}

#[test]
fn excluded_panes_skipped_and_excluded_origin_stays_local() {
    let m = mx(true, &[P3]);
    assert_eq!(
        route(Source::Keyboard, P1, &[P1, P2, P3], &all_live, &m),
        vec![P1, P2]
    );
    assert_eq!(
        route(Source::Keyboard, P3, &[P1, P2, P3], &all_live, &m),
        vec![P3]
    );
}

#[test]
fn agent_and_ai_never_fan_out() {
    let m = mx(true, &[]);
    assert_eq!(
        route(Source::Agent, P1, &[P1, P2, P3], &all_live, &m),
        vec![P1]
    );
    assert_eq!(
        route(Source::AiInsert, P1, &[P1, P2, P3], &all_live, &m),
        vec![P1]
    );
}

#[test]
fn dead_and_foreign_panes_never_targeted() {
    let live = |p: PaneId| p != P2;
    let m = mx(true, &[]);
    // P9 is not in this workspace; P2 is dead.
    assert_eq!(
        route(Source::Keyboard, P1, &[P1, P2, P3], &live, &m),
        vec![P1, P3]
    );
    assert!(route(Source::Keyboard, PaneId(9), &[P1, P3], &all_live, &m).is_empty());
    // A dead origin gets nothing.
    assert!(route(Source::Keyboard, P2, &[P1, P2, P3], &live, &mx(false, &[])).is_empty());
}

#[test]
fn multiexec_is_off_after_a_restart_but_exclusions_stay() {
    let m = mx(true, &[P2]);
    let back: MultiExec = serde_json::from_str(&serde_json::to_string(&m).unwrap()).unwrap();
    assert!(!back.on, "MultiExec must never come back on by itself");
    assert!(back.excluded.contains(&P2));
}
