# Stage 4: MultiExec, logging, highlighting, palette, workspaces Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans. Steps use checkbox (`- [ ]`) syntax.

**Goal:** At the end of this stage the owner can:
- type into many devices at once;
- log sessions to files;
- see output highlighted (default rules, Cisco/network rules, own rules);
- jump anywhere with a command palette;
- organise tabs in named workspaces.

**Architecture:**
- **One input router** tags every write with its source: keyboard, paste, MultiExec, AI insert, agent. MultiExec fan-out happens there and nowhere else. Agent writes are never fanned out.
- **facterm-core** gains:
  - `input` (routing, pure);
  - `logging` (ANSI-stripping log writer with timestamps and a file-name template);
  - `highlight` (rule sets compiled with `regex`);
  - `palette` (fuzzy scoring);
  - workspace operations.
- **The app** gains:
  - the MultiExec toggle and pane markers;
  - log settings;
  - the highlight overlay in the terminal view;
  - the palette modal;
  - a workspace switcher;
  - the tab context menu and the rest of the baseline shortcuts.

**Tech Stack:** `regex` 1 for the highlight rules.

**Spec:**
- `docs/superpowers/specs/2026-11-27-facterm-rust-rewrite-design.md`: Goals 5, 7, 8 and 11, and "Decisions settled → Input sources".
- Baseline sections:
  - §8: commands and shortcuts;
  - §9.5: tab menu and reorder;
  - §9.8: palette;
  - the highlighter rules table under §9.1 ("Output highlighter").

## Global Constraints

- Every earlier Global Constraint still applies.
- **MultiExec:**
  - It applies only to keyboard and paste input in the current workspace.
  - Every included pane shows an orange frame and a "MULTI" chip in its header. One click on the chip excludes or includes that pane.
  - Agent input is never fanned out.
  - Hidden workspaces are never targets.
- **The highlighter never changes the byte stream.** It:
  - colours only cells that have the default foreground;
  - skips the alternate screen and lines longer than 400 characters;
  - can be turned off from the toolbar.
- **Logs are plain text.** ANSI and OSC sequences are stripped and CR/LF normalised to the platform newline.
  - Lines can be prefixed `[YYYY-MM-DD HH:MM:SS] ` (UTC, labelled in Settings).
  - The file-name template uses `{session}`, `{host}`, `{date}` and `{time}`. Path separators and characters illegal on Windows are replaced with `_`.
  - A log write error turns logging off for that pane and shows a notice. It never interrupts the session.
- **Workspaces:**
  - Switching never disconnects anything.
  - Closing a workspace asks first if it has live sessions.
  - At least one workspace always exists.

## Review Focus

1. **MultiExec with a pane closed or reconnected mid-broadcast.** No panic, and bytes only go to live panes of the current workspace. A test covers this with a stale pane id in the router.
2. **A highlight regex that a user writes and that is invalid or catastrophic** (e.g. `(a+)+$`).
   - An invalid regex is rejected in Settings with its error.
   - The `regex` crate guarantees linear time, so a catastrophic one stays fast. A test checks a long line within a time bound.
3. **A session that outputs megabytes per second while logging.** Writes are buffered, and logging is cut off on disk-full with a notice. A test uses a writer that fails.
4. **Palette queries with Unicode or regex metacharacters.** No panic, and scoring stays sane. A test covers this.
5. **Closing the last workspace or the active one.** The index stays valid and a fresh "Default" is created if needed. A test covers this.

---

### Task 1: Input router

**Files:** `crates/facterm-core/src/input.rs` and `crates/facterm-core/tests/input.rs`.

**Produces:**
- `Source{Keyboard, Paste, MultiExec, AiInsert, Agent}`.
- `MultiExec{on: bool, excluded: BTreeSet<PaneId>}`, with serde default, stored per `Workspace` (`Workspace.multiexec`).
- `route(src: Source, from: PaneId, ws_panes: &[PaneId], live: &dyn Fn(PaneId) -> bool, mx: &MultiExec) -> Vec<PaneId>`. Rules:
  - Keyboard or Paste, with MultiExec on and `from` included: every live, non-excluded pane of the workspace, with `from` first.
  - `from` excluded, or MultiExec off: just `from`.
  - Agent or AiInsert: just `from`.
  - Never a pane outside `ws_panes`, and never a dead one.

- [ ] **Tests:**
  - `off_sends_to_origin_only`
  - `on_fans_out_keyboard_and_paste`
  - `excluded_panes_skipped_and_excluded_origin_stays_local`
  - `agent_and_ai_never_fan_out`
  - `dead_and_foreign_panes_never_targeted`
- [ ] **Commit** `feat(core): input router with sources and MultiExec rules`.

### Task 2: MultiExec in the app

**Files:** `app.rs`, `ui/panes.rs`, `ui/toolbar.rs` and `shortcuts.rs`.

- The toolbar gets a "MultiExec" toggle, active per workspace.
- Shortcut: Cmd+Shift+M on macOS, Ctrl+Shift+M elsewhere.
- Every `PaneEvent::Input` and paste goes through `route`.
- Pane markers: an orange 2 px frame and a "MULTI" chip in the header (headers are always shown while MultiExec is on). Clicking the chip toggles that pane's exclusion. An excluded pane shows a grey "excluded" chip.
- The status bar shows `MultiExec · N panes`.

- [ ] **Tests:**
  - `toggle_multiexec_shortcut_per_os`
  - `paste_goes_through_router` (an app-level pure helper `targets_for(ev)`)
- [ ] **Commit** `feat(app): MultiExec`.

### Task 3: Session logging

**Files:** `crates/facterm-core/src/logging.rs`, `crates/facterm-core/tests/logging.rs`, `settings.rs`, `session.rs`, `profile.rs` (`SessionProfile.log: Option<bool>`, where `None` follows the global setting), `ui/settings.rs` and the session dialog.

**Produces:**
- `LogPrefs{enabled: bool, folder: Option<String>, template: String /*"{session}_{date}_{time}.log"*/, timestamps: bool}`, stored in Settings.
- `file_name(template, session, host, now) -> String`, sanitised.
- `LogWriter::new(w: Box<dyn Write + Send>, timestamps: bool)`.
- `feed(&mut self, bytes) -> io::Result<()>`: strips CSI, OSC, ESC-x and other C0 control bytes except TAB; a CR alone is dropped when followed by LF, otherwise it ends the line. It buffers output with a `BufWriter`.
- `flush()`.
- `SessionRuntime::start` takes `Option<LogTarget{path, timestamps}>`. On an error the pump task turns logging off and returns a notice through `SessionRuntime::take_notices()`.

- [ ] **Tests:**
  - `strips_ansi_and_osc`
  - `crlf_and_bare_cr`
  - `timestamps_at_line_starts_only`
  - `template_sanitises`
  - `failing_writer_disables_and_reports`
  - `split_escape_across_feeds`
- [ ] **Commit** `feat: session logging to files`.

### Task 4: Highlighting

**Files:** `crates/facterm-core/src/highlight.rs`, its tests, `facterm-term/src/view.rs`, `settings.rs`, `ui/settings.rs` and `ui/toolbar.rs`.

**Produces:**
- `Rule{name, pattern, color: [u8;3], case_insensitive: bool}`.
- `Scheme{Default, Network}`.
- `Highlighter::new(scheme, user: &[Rule]) -> Result<Highlighter, String>`. Network adds:
  - interface names (`Gi0/1`, `TenGigabitEthernet1/0/1`, `ge-0/0/0`, `eth0`, `Vlan10`);
  - `administratively down` (red), `up/up`, `connected`/`notconnect`;
  - `permit` (green) and `deny` (red);
  - VLAN and AS numbers;
  - `%[A-Z0-9_-]+-\d-[A-Z0-9_]+` syslog mnemonics, coloured by severity digit (0–3 red, 4 amber, 5–7 grey).
- `spans(&self, line: &str) -> Vec<(usize /*char start*/, usize /*char end*/, [u8;3])>`: later rules win overlaps; lines over 400 characters give nothing.
- `TerminalView::highlighter(Option<&Highlighter>)` repaints matching cells that have the default foreground. It is off on the alternate screen.
- Settings: `highlight: bool` (true), `highlight_scheme`, `highlight_rules: Vec<Rule>`. The rule editor validates each regex.

- [ ] **Tests:**
  - `default_rules_match_ip_mac_error_ok_time`
  - `network_rules_match_interfaces_and_states`
  - `syslog_severity_colours`
  - `invalid_user_regex_is_error`
  - `long_line_skipped`
  - `pathological_regex_is_fast`
  - `overlap_last_rule_wins`
  - In view: `highlight_skips_coloured_cells` (a pure helper `apply(cells, spans)`).
- [ ] **Commit** `feat: keyword highlighting (default, network, user rules)`.

### Task 5: Command palette

**Files:** `crates/facterm-core/src/palette.rs` (scoring), its tests, `ui/palette.rs`, `app.rs` and `shortcuts.rs` (Cmd+P / Ctrl+Shift+P).

**Produces:**
- `score(query, text) -> i32`, following baseline §9.8 exactly:
  - substring: 100 − index, +20 at position 0;
  - otherwise subsequence with streak and word-start bonuses;
  - final score = max(label, 0.8 × (label + detail)).
- `rank(query, items: &[(label, detail)]) -> Vec<usize>`.
- Items: open tabs (all workspaces, with the workspace name in the detail), saved sessions (Enter opens a tab, Shift+Enter a split), Local shell, and every command with its shortcut hint.

- [ ] **Tests:**
  - `substring_beats_subsequence`
  - `prefix_bonus`
  - `word_start_bonus`
  - `no_match_is_zero`
  - `unicode_and_metachar_queries`
  - `rank_orders_by_score`
- [ ] **Commit** `feat(app): command palette`.

### Task 6: Workspaces

**Files:** `crates/facterm-core/src/workspace.rs` (operations), the store tests, `ui/workspaces.rs` and `app.rs`.

**Produces:**
- `WorkspaceState::add(name) -> usize`, `rename(i, name)`, `remove(i) -> Option<Workspace>` (keeps one, fixes `active`), and `switch(i)`.
- **UI:** a workspace switcher at the left of the tab bar: the current name, then a menu with the workspaces, New workspace…, Rename…, Close….
- Closing asks first if any of its panes is live, then closes those sessions.
- The palette lists workspaces.
- Shortcuts: Cmd+Ctrl+1…9 on macOS; Ctrl+Alt+Shift+1…9 elsewhere.

- [ ] **Tests:**
  - `add_rename_switch`
  - `remove_active_and_last_keeps_valid_state`
  - `panes_survive_switch` (the runtime keeps sessions)
- [ ] **Commit** `feat(app): workspaces`.

### Task 7: Tab menu, reorder, export, remaining shortcuts

**Files:** `ui/tabbar.rs`, `app.rs` and `shortcuts.rs`.

- **Tab context menu:** Duplicate in new tab, Reconnect, Close tab, Close other tabs, Close tabs to the right.
- **Reorder:** drag a tab to reorder, with a 2 px insertion marker. Cmd+Shift+[ / ] already cycle tabs, so the moves get their own keys:

  | Action | macOS | Windows / Linux |
  |---|---|---|
  | Move tab left | Cmd+Alt+Shift+[ | Ctrl+Shift+PageUp |
  | Move tab right | Cmd+Alt+Shift+] | Ctrl+Shift+PageDown |

- **Terminal → Export output…:** saves the full buffer as text (save dialog, name from the session).
- **Wheel over the tab strip** scrolls it horizontally when tabs overflow.

- [ ] **Tests:**
  - `close_others_and_to_right`
  - `move_tab_left_right_clamped`
  - `export_file_name`
  - `shortcut_table_tab_moves`
- [ ] **Commit** `feat(app): tab menu, reorder, export, shortcuts`.
