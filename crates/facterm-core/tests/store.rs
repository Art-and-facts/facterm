use facterm_core::layout::{PaneId, PaneNode};
use facterm_core::profile::SessionProfile;
use facterm_core::store::{LoadOutcome, Store};
use facterm_core::workspace::{Tab, WorkspaceState};

fn sample_state() -> WorkspaceState {
    let mut s = WorkspaceState::default();
    for _ in 0..2 {
        let tab_id = s.alloc_id();
        let pane = PaneId(s.alloc_id());
        s.workspaces[0].tabs.push(Tab {
            id: tab_id,
            title: None,
            color: None,
            root: PaneNode::Leaf {
                pane,
                profile: SessionProfile::local_default(),
            },
            focused: pane,
            zoomed: None,
            explorer: false,
        });
    }
    s
}

#[test]
fn save_then_load_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path().to_path_buf());
    let state = sample_state();
    store.save("workspaces", &state).unwrap();
    match store.load::<WorkspaceState>("workspaces") {
        LoadOutcome::Loaded(v) => assert_eq!(v, state),
        other => panic!("expected Loaded, got {other:?}"),
    }
}

#[test]
fn missing_file_returns_default() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path().to_path_buf());
    match store.load::<WorkspaceState>("workspaces") {
        LoadOutcome::Missing(v) => assert_eq!(v, WorkspaceState::default()),
        other => panic!("expected Missing, got {other:?}"),
    }
}

#[test]
fn corrupt_file_is_moved_aside() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("workspaces.json");
    std::fs::write(&path, "{not json").unwrap();
    let store = Store::new(dir.path().to_path_buf());
    match store.load::<WorkspaceState>("workspaces") {
        LoadOutcome::Recovered { value, moved_to } => {
            assert_eq!(value, WorkspaceState::default());
            assert!(moved_to.exists());
            let name = moved_to.file_name().unwrap().to_string_lossy().to_string();
            assert!(name.starts_with("workspaces.json.bad-"), "{name}");
            assert!(!path.exists());
        }
        other => panic!("expected Recovered, got {other:?}"),
    }
}

#[test]
fn future_version_is_moved_aside() {
    let dir = tempfile::tempdir().unwrap();
    let mut state = serde_json::to_value(sample_state()).unwrap();
    state["version"] = 999.into();
    std::fs::write(dir.path().join("workspaces.json"), state.to_string()).unwrap();
    let store = Store::new(dir.path().to_path_buf());
    assert!(matches!(
        store.load::<WorkspaceState>("workspaces"),
        LoadOutcome::Recovered { .. }
    ));
}

#[test]
fn save_is_atomic_and_creates_dir() {
    let dir = tempfile::tempdir().unwrap();
    let nested = dir.path().join("a/b");
    let store = Store::new(nested.clone());
    store.save("workspaces", &sample_state()).unwrap();
    store.save("workspaces", &sample_state()).unwrap();
    let names: Vec<String> = std::fs::read_dir(&nested)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(names, vec!["workspaces.json".to_string()]);
}

#[test]
fn default_workspace_state_shape() {
    let s = WorkspaceState::default();
    assert_eq!(s.version, 1);
    assert_eq!(s.workspaces.len(), 1);
    assert_eq!(s.workspaces[0].name, "Default");
    assert!(s.workspaces[0].tabs.is_empty());
    assert_eq!(
        s.workspaces[0].agent_access,
        facterm_core::workspace::AgentAccess::Off
    );
}

#[test]
fn alloc_id_is_monotonic() {
    let mut s = WorkspaceState::default();
    let a = s.alloc_id();
    let b = s.alloc_id();
    assert!(b > a);
}

fn tab_with(pane: u64, tab_id: u64) -> Tab {
    Tab {
        id: tab_id,
        title: None,
        color: None,
        root: PaneNode::Leaf {
            pane: PaneId(pane),
            profile: SessionProfile::local_default(),
        },
        focused: PaneId(pane),
        zoomed: None,
        explorer: false,
    }
}

#[test]
fn repair_fixes_indices_and_ids() {
    let mut s = WorkspaceState::default();
    s.workspaces[0].tabs.push(tab_with(50, 51));
    s.workspaces[0].tabs[0].focused = PaneId(999);
    s.workspaces[0].tabs[0].zoomed = Some(PaneId(998));
    s.workspaces[0].active_tab = 7;
    s.active = 3;
    s.next_id = 2;
    s.repair();
    assert_eq!(s.active, 0);
    assert_eq!(s.workspaces[0].active_tab, 0);
    assert_eq!(s.workspaces[0].tabs[0].focused, PaneId(50));
    assert_eq!(s.workspaces[0].tabs[0].zoomed, None);
    assert!(s.next_id > 51, "next_id {}", s.next_id);
}

#[test]
fn repair_restores_a_workspace_when_none() {
    let mut s = WorkspaceState::default();
    s.workspaces.clear();
    s.repair();
    assert_eq!(s.workspaces.len(), 1);
    assert_eq!(s.active, 0);
}

#[test]
fn repair_renumbers_duplicate_pane_ids() {
    let mut s = WorkspaceState::default();
    s.workspaces[0].tabs.push(tab_with(5, 6));
    s.workspaces[0].tabs.push(tab_with(5, 7));
    s.repair();
    let a = s.workspaces[0].tabs[0].root.leaves()[0];
    let b = s.workspaces[0].tabs[1].root.leaves()[0];
    assert_ne!(a, b);
    assert_eq!(s.workspaces[0].tabs[1].focused, b);
}

#[cfg(unix)]
fn chmod(path: &std::path::Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// A file we cannot read right now (locked, permissions) is not "corrupt":
/// it must stay where it is, and the caller is told not to save over it.
#[cfg(unix)]
#[test]
fn unreadable_file_is_left_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::new(dir.path().to_path_buf());
    store.save("workspaces", &sample_state()).unwrap();
    let path = dir.path().join("workspaces.json");
    chmod(&path, 0o000);
    if std::fs::read(&path).is_ok() {
        chmod(&path, 0o644);
        return; // running as root: permissions are not enforced
    }
    let out = store.load::<WorkspaceState>("workspaces");
    chmod(&path, 0o644);
    assert!(matches!(out, LoadOutcome::Failed { .. }), "{out:?}");
    assert!(path.exists());
}

/// A corrupt file that cannot be moved aside must not be reported as moved,
/// and must not be overwritten later.
#[cfg(unix)]
#[test]
fn corrupt_file_that_cannot_be_moved_is_reported_as_failed() {
    let dir = tempfile::tempdir().unwrap();
    let sub = dir.path().join("ro");
    std::fs::create_dir(&sub).unwrap();
    let path = sub.join("workspaces.json");
    std::fs::write(&path, "{not json").unwrap();
    chmod(&sub, 0o555);
    let probe = sub.join("probe");
    if std::fs::write(&probe, "x").is_ok() {
        let _ = std::fs::remove_file(&probe);
        chmod(&sub, 0o755);
        return; // running as root
    }
    let out = Store::new(sub.clone()).load::<WorkspaceState>("workspaces");
    chmod(&sub, 0o755);
    assert!(matches!(out, LoadOutcome::Failed { .. }), "{out:?}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{not json");
}

// ------------------------------------------------------------ workspace ops

#[test]
fn add_rename_switch() {
    let mut s = WorkspaceState::default();
    let i = s.add("Lab");
    assert_eq!((i, s.workspaces.len(), s.active), (1, 2, 0));
    s.switch(i);
    assert_eq!(s.active, 1);
    s.rename(1, "  Lab B ");
    assert_eq!(s.workspaces[1].name, "Lab B");
    s.rename(1, "   ");
    assert_eq!(s.workspaces[1].name, "Lab B", "blank names are ignored");
    s.switch(99);
    assert_eq!(s.active, 1, "out of range is ignored");
    assert_ne!(s.workspaces[0].id, s.workspaces[1].id);
}

#[test]
fn remove_active_and_last_keeps_valid_state() {
    let mut s = WorkspaceState::default();
    s.add("B");
    s.add("C");
    s.switch(2);
    let gone = s.remove(2).unwrap();
    assert_eq!(gone.name, "C");
    assert_eq!(s.active, 1);
    s.switch(0);
    s.remove(1);
    assert_eq!(s.active, 0);
    // Removing the only workspace leaves a fresh Default.
    s.remove(0);
    assert_eq!(s.workspaces.len(), 1);
    assert_eq!(s.workspaces[0].name, "Default");
    assert_eq!(s.active, 0);
    assert!(s.remove(5).is_none());
}

#[test]
fn agent_raw_defaults_off_and_old_files_load() {
    let s = WorkspaceState::default();
    assert!(
        !s.workspaces[0].agent_raw,
        "agents get redacted output by default"
    );
    let old = r#"{"version":1,"workspaces":[{"id":1,"name":"W","agent_access":"full"}],"active":0,"next_id":2}"#;
    let s: WorkspaceState = serde_json::from_str(old).unwrap();
    assert!(!s.workspaces[0].agent_raw);
    assert_eq!(
        s.workspaces[0].agent_access,
        facterm_core::workspace::AgentAccess::Full
    );
}
