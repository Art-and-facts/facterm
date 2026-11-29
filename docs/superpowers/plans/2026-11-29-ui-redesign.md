# UI Redesign Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Give facterm a sleek Termius-style interface: Phosphor icons, the Inter font, new tokens, an icon rail, a Hosts home screen, and tabs in the title bar. Behaviour is unchanged.

**Architecture:**
- **Look:** a token and kit layer (`theme.rs`, `ui/kit.rs`, `ui/icons.rs`) that every screen draws through.
- **Layout:** new shell pieces (`ui/rail.rs`, `ui/home.rs`, a rewritten `ui/tabbar.rs`) wired in `app.rs::ui`. `ui/toolbar.rs` is deleted.
- **Home:** a UI flag (`FactermApp::home`), not a workspace tab.
- **Tests:** pure layout and state logic is unit-tested. Visuals are checked through `FACTERM_SMOKE_SHOT` screenshots.

**Tech Stack:** Rust 1.100, egui/eframe 0.37, embedded TTFs (Inter 4.1, Phosphor 2.1.1 Regular and Fill).

**Spec:** `docs/superpowers/specs/2026-11-29-ui-redesign-design.md`

## Global Constraints

- **Presentation only:** no change to transports, SFTP, TFTP, MultiExec logic, the AI or MCP code, or the saved workspace format.
- **Shortcuts:** every existing keyboard shortcut keeps its binding (`shortcuts.rs` tests stay unchanged and green).
- **Contrast:** every text/background token pair must be at least 4.5:1, in dark and light.
- **No new crates:** Phosphor and Inter are embedded TTFs, with their licences in `crates/facterm/assets/fonts/`. IBM Plex is removed.
- **Icons:** one source of icons, `ui/icons.rs` codepoints. No painter-drawn icons and no text-only buttons, except dialog actions.
- **Platforms:** macOS uses the full-size content view with the tab strip in the title-bar row. Windows and Linux keep the native frame.
- **Verification:** `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings` and the four-platform CI stay green.
- **Commits:** no Claude attribution and no Co-Authored-By lines.

## Review Focus

1. **Huge libraries (300+ hosts, deep folders):** Home must not stutter, and search must stay instant. Grid default switches to list at ≥ 60 hosts. A Task 7 test covers the default; the reviewer checks per-frame allocation.
2. **Narrow window (900 px minimum):** the tab strip with many tabs plus the action icons must not overlap or hide the `+`. Tabs shrink to a minimum, then the strip scrolls. A Task 6 test covers the tab-width maths.
3. **Light theme:** every screen must be legible in light mode, with no hard-coded dark colours left (the old `PANE_HEADER_*` constants). Task 2 contrast test plus the light screenshots in Task 11.
4. **macOS full screen:** the traffic-light inset must drop to 0, and the window drag must not trigger while clicking a tab. A Task 4 test covers the inset.
5. **Keyboard-only use:** `/` and arrows on Home, Enter connects, F2/Delete as in the tree. Escape from the Home search returns focus to the grid. Task 7 tests.

---

### Task 1: Fonts and the icon set

**Files:**
- Create: `crates/facterm/assets/fonts/{Inter-Regular,Inter-Medium,Inter-SemiBold}.ttf`, `OFL-Inter.txt`, `Phosphor-Regular.ttf`, `Phosphor-Fill.ttf`, `LICENSE-Phosphor.txt` (from the verified downloads in the scratchpad `dl/`)
- Delete: `IBMPlexSans-*.ttf`, `OFL-IBMPlex.txt`
- Modify: `crates/facterm/src/fonts.rs`
- Rewrite: `crates/facterm/src/ui/icons.rs` (drop the painter icons and update their callers)

**Interfaces:**
- **Produces:**
  - `fonts::FAMILY_UI_MEDIUM` (now Inter Medium) and `fonts::FAMILY_UI_SEMIBOLD`.
  - `fonts::FAMILY_ICON_FILL`. Phosphor Regular is a fallback in `Proportional`, so icons render inline in any proportional text.
  - In `icons`: `pub const NAME: char` for each icon (codepoints from the Phosphor 2.1.1 CSS):
    HOUSE e2c2, HARD_DRIVES e2a0, HARD_DRIVE e29e, FOLDER e24a, FOLDER_SIMPLE e25a, FOLDER_PLUS e25e, ARROWS_DOWN_UP e098, SPARKLE e6a2, ROBOT e762, GEAR e272, TERMINAL eae8, PLUGS eb56, USB e956, FLASK e79e, SPLIT_H e870, SPLIT_V e874, BROADCAST e0f2, HIGHLIGHTER ec76, SEARCH e30c, ARROWS_OUT e0a2, ARROWS_IN e09a, X e4f6, PLUS e3d4, CARET_DOWN e136, CARET_RIGHT e13a, CARET_UP e13c, GRID e464, LIST e2f2, WARNING e4e0, WARNING_CIRCLE e4e2, CHECK_CIRCLE e184, CIRCLE e18a, DOTS e1fe, KEY e2d6, SHIELD e40c, DOWNLOAD e20c, UPLOAD e4c0, REFRESH e036, COPY e1ca, TRASH e4a6, PENCIL e3b4, INFO e2ce, LIGHTNING e2de, GLOBE e288, DESKTOP e562, ERASER e21e, PLUG e946, SIDEBAR ec24, TAG e478, PALETTE e6c8.
  - `icons::ALL: &[(&str, char)]`, used by the coverage test.
  - `icons::for_kind(&SessionKind) -> char`: Local → TERMINAL, Ssh → HARD_DRIVE, Telnet → PLUGS, Serial → USB, Sim → FLASK, Unsupported → DESKTOP.

- [ ] **Step 1: Write the failing tests** in `fonts.rs`:
  - `every_icon_has_a_glyph_in_both_weights`: build a `egui::Context` with `fonts::definitions()`, run one frame, and assert `fonts.has_glyph(&FontId::proportional(14.0), c)` for every `icons::ALL` entry, and the same with the `FAMILY_ICON_FILL` family.
  - `inter_is_the_ui_face`: `definitions().families[&Proportional][0] == "inter-regular"`.
  - `plex_is_gone`: no font_data key contains `plex`.
- [ ] **Step 2: Run them.** `cargo test -p facterm fonts::` → FAIL (no `icons::ALL`, Plex present).
- [ ] **Step 3: Implement.** Copy the font files in, rewrite `icons.rs`, and update `fonts::definitions()`. Replace the three painter icons (`chevron`, `folder`, `plus`) at their call sites with glyph text in the same colour (CARET_RIGHT/CARET_DOWN, FOLDER_PLUS, PLUS).
- [ ] **Step 4: Run.** `cargo test -p facterm` → PASS. `cargo build` → no warnings.
- [ ] **Step 5: Commit.** `feat(ui): Inter and Phosphor icon fonts`

### Task 2: Tokens v2 and global visuals

**Files:** Modify `crates/facterm/src/theme.rs`, plus every `t.<field>` user (235 sites, a mechanical rename), and `crates/facterm-term` only if it reads the tokens (it does not today).

**Interfaces:**
- **Produces:** `Tokens { dark, window, rail, surface, card, hover, field, border, text, text_dim, accent, success, warning, danger, multiexec }`, with the spec's §1 values plus `field` (input/inactive fill: dark `#23272f`, light `#eef0f3`). `Tokens::selected() -> Color32` (accent at 18% dark / 12% light). `theme::contrast(a, b) -> f32` (WCAG ratio). `theme::RADIUS_S/M/L = 6/10/14`, `theme::SHADOW` per theme.
- **Rename map** (in this order): `accent→hover`, then `primary→accent`, `background→window`, `foreground→text`, `chrome→rail`, `sidebar→surface`, `muted_fg→text_dim`, `muted→field`, `destructive→danger`. `theme::MULTIEXEC` becomes `t.multiexec`. The `PANE_HEADER_*` constants are deleted; pane headers use `surface` / `text` / `text_dim`.
- `apply()` sets `corner_radius` on widgets, windows and menus (RADIUS_S for widgets, M for menus, L for windows), shadows on windows and popups, `spacing.item_spacing = (8, 6)`, `button_padding = (10, 5)`, `interact_size.y = 28`, hover/active fills from `hover`, and the selection from `accent`.

- [ ] **Step 1: Failing tests** in `theme.rs`:
  - `text_pairs_meet_contrast`: for DARK and LIGHT, `contrast(text, x) >= 4.5` and `contrast(text_dim, x) >= 4.5` for x in {window, rail, surface, card, field}, and `contrast(white or window, accent) >= 3.0` for the primary button text.
  - `contrast_of_black_on_white_is_21`.
  - Keep the existing `resolve` tests.
- [ ] **Step 2:** `cargo test -p facterm theme::` → FAIL (no `contrast`).
- [ ] **Step 3:** Implement the tokens and `contrast`. Apply the rename map with `sed` over `crates/facterm/src`, then `cargo build` and fix leftovers. Tune any hex that fails contrast, staying close to the spec value.
- [ ] **Step 4:** `cargo test --workspace` → PASS. Clippy is clean.
- [ ] **Step 5: Commit.** `feat(ui): new colour tokens, radii, shadows`

### Task 3: The component kit

**Files:** Create `crates/facterm/src/ui/kit.rs`. Register it in `ui/mod.rs`.

**Interfaces:**
- **Produces** (each takes `t: &Tokens`):
  - `icon_button(ui, icon: char, tip: &str, on: bool) -> Response`: 28×28, ghost.
  - `primary_button(ui, label) -> Response`, `secondary_button`, `danger_button`. `primary_button` takes an optional leading icon via `primary_button_icon(ui, icon, label)`.
  - `search_field(ui, &mut String, hint, id) -> Response`: filled, with a leading SEARCH glyph and an accent focus ring.
  - `segmented<T: PartialEq + Copy>(ui, &mut T, &[(T, Option<char>, &str)]) -> bool` (true when changed).
  - `toggle(ui, &mut bool) -> Response`: an iOS switch with a 120 ms animation.
  - `toggle_row(ui, &mut bool, label, help: Option<&str>) -> Response`: label left, switch right.
  - `menu_item(ui, icon: Option<char>, label, shortcut: Option<&str>) -> Response`.
  - `chip(ui, text, color)`, `badge(ui, n)`, `status_dot(painter, center, Option<&PaneStatus>, t)` (moved from sidebar.rs).
  - `card_frame(t) -> egui::Frame`, `section_header(ui, text)`.
  - A pure helper: `icon_color(on: bool, hovered: bool, enabled: bool, t) -> Color32`.

- [ ] **Step 1: Failing tests:**
  - `icon_color_states`: disabled → `text_dim` at 40% alpha, idle → `text_dim`, hovered → `text`, on → `accent`.
  - `segmented_reports_change`: drive it with `egui::Context::run` and a simulated click on the second option's rect, using `egui::RawInput` with pointer events. Assert it returns true and the value changed.
  - `toggle_flips`, done the same way.
- [ ] **Step 2:** `cargo test -p facterm kit::` → FAIL.
- [ ] **Step 3:** Implement. Move `status_dot` from sidebar.rs and re-point its callers.
- [ ] **Step 4:** Tests PASS. The workspace suite is green.
- [ ] **Step 5: Commit.** `feat(ui): component kit`

### Task 4: Window frame and title-bar row

**Files:** Modify `crates/facterm/src/main.rs`. Create `crates/facterm/src/ui/chrome.rs`.

**Interfaces:**
- **Produces:**
  - `chrome::title_inset(os: Os, fullscreen: bool) -> f32`: macOS not full screen → 78.0; otherwise 0.0.
  - `chrome::TITLE_ROW_H = 38.0`.
  - `chrome::drag_region(ui, rect)`: senses a drag on empty space and sends `ViewportCommand::StartDrag`. A double-click sends `ViewportCommand::Maximized(!maximized)`.
  - The `main.rs` viewport on macOS adds `.with_fullsize_content_view(true).with_titlebar_shown(false).with_title_shown(false)`. Other OSes are unchanged.
- **Consumes:** `crate::shortcuts::Os` (the existing enum used by `tabbar::show`).

- [ ] **Step 1: Failing test** `title_inset_by_os_and_fullscreen`: (Mac, false) → 78, (Mac, true) → 0, (Windows, false) → 0, (Linux, false) → 0.
- [ ] **Step 2:** FAIL.
- [ ] **Step 3:** Implement. The tab strip panel uses `TITLE_ROW_H` on macOS and the inset on its left (wired in Task 6). Fullscreen comes from `ctx.input(|i| i.viewport().fullscreen)`.
- [ ] **Step 4:** PASS. Launch with `FACTERM_SMOKE_SHOT` and check the traffic lights sit over the rail and the strip, with nothing hidden under them.
- [ ] **Step 5: Commit.** `feat(ui): full-size content view on macOS`

### Task 5: Icon rail and the new commands

**Files:**
- Create `crates/facterm/src/ui/rail.rs`.
- Modify `shortcuts.rs`: add `AppCommand::{ShowHome, ToggleHighlight, ToggleTftp, OpenSettings}` and their palette labels "Go to Hosts", "Toggle highlighting", "TFTP server…" and "Settings…". They get no new key bindings, except that `ShowHome` takes none.
- Modify `app.rs`: `run()` arms for the new commands, the `home: bool` field, and the rail panel.

**Interfaces:**
- **Produces:**
  - `rail::Item { Hosts, Files, Tftp, Ai, Agent, Settings }`
  - `rail::View { home, files_on, files_ok, tftp_running, tftp_open, ai_on, agent: Option<usize> /* None hides it; Some(pending) */ }`
  - `rail::WIDTH = 52.0`
  - `rail::show(ui, &View, t) -> Option<Item>`
  - `rail::item_command(Item) -> AppCommand`: Hosts → ShowHome, Files → ToggleExplorer, Tftp → ToggleTftp, Ai → ToggleAi, Settings → OpenSettings, Agent → (handled in app: opens the activity window).
  - `FactermApp::home: bool`. True at launch when the active workspace has no tabs. Set by ShowHome. Cleared by `select_tab`, `new_*_tab` and `open_profile`. Set again when `remove_tab` leaves the workspace empty, and on GotoWorkspace into a workspace with no tabs.
  - `NextTab`/`PrevTab` while `home` → `home = false`, active tab unchanged.

- [ ] **Step 1: Failing tests:**
  - In `rail.rs`: `item_command_map` (as above).
  - In `shortcuts.rs`: `new_commands_in_palette` (all four labels are in COMMANDS) and `new_commands_unbound` (no key resolves to them).
  - In `app.rs`, a test module using `FactermApp::new_for_test` if one exists, otherwise a pure `fn home_after(event, has_tabs) -> bool` extracted to `ui/home.rs` and tested: `home_rules` covers launch with and without tabs, remove the last tab, select tab, NextTab while home, and GotoWorkspace to an empty workspace.
- [ ] **Step 2:** FAIL.
- [ ] **Step 3:** Implement. Add the rail as `egui::Panel::left("rail").exact_size(rail::WIDTH)` before the sidebar. The selected item is an accent pill with a Fill-weight glyph. Tooltips show the shortcut text from `shortcuts`. The Agent item appears only while the connector runs, with a badge.
- [ ] **Step 4:** PASS. The suite is green.
- [ ] **Step 5: Commit.** `feat(ui): icon rail; Highlight, TFTP, Settings in the palette`

### Task 6: Tab strip rewrite and toolbar removal

**Files:** Rewrite `crates/facterm/src/ui/tabbar.rs`. Delete `crates/facterm/src/ui/toolbar.rs`. Modify `app.rs`.

**Interfaces:**
- **Consumes:** `chrome::{title_inset, drag_region, TITLE_ROW_H}`, `kit::*`, `icons::for_kind`, `FactermApp::home`.
- **Produces:**
  - `TabInfo` gains `kind_icon: char`.
  - `TabBarAction` gains `Home`, `NewKind(NewKind)` with `enum NewKind { Ssh, Telnet, Serial, Local, Sim }` (opens the session dialog preset to that kind; `Local` opens a local tab), and `Terminal(TermAction)` with `enum TermAction { SplitRight, SplitDown, MultiExec, Highlight, Find }`.
  - `tabbar::show(ui, &StripView, t, os) -> Option<TabBarAction>`, where `StripView { tabs, active, home, workspaces, active_ws, agent_view, pending, term: Option<TermState { multiexec_on, highlight_on, find_on }> }`.
  - The pure helper `tabbar::tab_widths(available: f32, n: usize) -> (f32 /*each*/, bool /*scroll*/)`: max 220 and min 96. Scrolling starts when `n * 96 > available`.
  - `toolbar::Action` is gone. Its every variant maps per the spec's §6 table.
  - The test-only `ACTION_MAP: &[(&str, &str)]` in `app.rs` lists every former toolbar action by name against where it lives now.
- The session dialog grows a `preset_kind` in `ui/session_dialog.rs` (it already has the kind selector, so this only sets the initial value).
- Quick connect: `Cmd+L` runs `QuickConnect`, which now sets `home = true` and focuses the Home search field (wired in Task 7; until then it focuses the sidebar filter).

- [ ] **Step 1: Failing tests:**
  - `tab_widths_shrink_then_scroll`: (2000, 5) → (220, false); (900, 6) → 900/6 clamped to (150, false); (900, 12) → (96, true).
  - `former_toolbar_actions_all_mapped`: `ACTION_MAP` has 14 entries covering exactly the 14 old variant names (NewSession, NewLocal, SplitRight, SplitDown, ToggleZoom, ToggleExplorer, Find, ToggleSidebar, Quick, Tftp, MultiExec, Highlight, Ai, Settings), each target non-empty, and each palette-claimed target exists in `shortcuts::COMMANDS`.
  - `with_badge` keeps its tests.
- [ ] **Step 2:** FAIL.
- [ ] **Step 3:** Implement the strip in the order Home, workspace pill, tabs, `+`▾, spacer (drag region), then the terminal icons. Kind icon, title, status dot, `+n`, AGENT badge, × on hover. Keep drag-to-reorder, the context menu and the session drop. On macOS the panel is `TITLE_ROW_H` tall with `title_inset` padding. Remove the toolbar panel and `ToolbarState`, moving quick-connect parsing into home (Task 7).
- [ ] **Step 4:** PASS. Take a screenshot with 1 tab and with 12 tabs at 900 px wide (`FACTERM_SMOKE_SPLITS` plus extra tabs through a new `FACTERM_SMOKE_TABS=n`). Nothing overlaps.
- [ ] **Step 5: Commit.** `feat(ui): Termius-style tab strip; toolbar removed`

### Task 7: Hosts home screen

**Files:** Create `crates/facterm/src/ui/home.rs`. Modify `settings.rs` (add `home_view: Option<HomeView>`, serde default None), `app.rs` (replace `welcome()`) and `ui/sidebar.rs` (expose the tree drawing as a reusable `SidebarState::show_tree(ui, view, expanded)` used by both the side panel and Home list mode).

**Interfaces:**
- **Produces:**
  - `enum HomeView { Grid, List }`
  - `home::default_view(stored: Option<HomeView>, host_count: usize) -> HomeView` (stored wins; otherwise Grid below 60, List at 60 or more).
  - `HomeState { folder: Vec<String> /*breadcrumb*/, selected: Option<Sel>, search: String, focus_search: bool }`, with `enum Sel { Folder(String), Host(String) }`.
  - `home::columns(width: f32) -> usize`: card 220 + gap 12, inner padding 24 each side, minimum 1.
  - `home::grid_nav(sel_index: usize, len: usize, cols: usize, key: Nav) -> usize`: Up/Down by `cols`, Left/Right by 1, clamped.
  - `home::Entry { Quick(QuickTarget), Folder { path, name, count }, Host { id, name, sub, folder_path, kind } }`.
  - `home::entries(lib, folder: &[String], search: &str) -> Vec<Entry>`. With search: `Quick` first when `parse_quick_connect` succeeds, then matching hosts across all folders (folder_path filled in). Without search: the folders in the current folder, then its hosts.
  - `home::Action { Connect(String), Quick(QuickTarget), OpenFolder(Vec<String>), Edit(String), …same context actions as sidebar::Action, NewKind(NewKind), NewLocal, Import, SetView(HomeView) }`.
  - `home::show(ui, &mut HomeState, &mut SidebarState, &HomeViewArgs { lib, statuses, view, t }, expanded) -> Vec<home::Action>`.
  - The side tree panel (Cmd+B) is not drawn while `home` is true.

- [ ] **Step 1: Failing tests:**
  - `default_view_threshold`: (None, 59) → Grid, (None, 60) → List, (Some(Grid), 500) → Grid.
  - `columns_from_width`: 268 → 1, 500 → 1, 512 → 2, 1200 → 4.
  - `grid_nav_moves`: in a 10-item grid with 4 columns, index 1 Down → 5, 9 Down → 9, 0 Left → 0, 3 Right → 4.
  - `entries_root_folders_first`, `entries_search_flattens_with_paths` and `entries_search_quick_connect_first` (search "admin@10.0.0.1:2222" → first is `Quick` with port 2222).
  - `entries_300_hosts_fast`: a 300-host, 30-folder library, search "sw" → under 5 ms in release, and under 50 ms in debug (a guard against accidental quadratic work).
- [ ] **Step 2:** FAIL.
- [ ] **Step 3:** Implement:
  - **Header:** "Hosts" with the count, `kit::search_field` (`/` focuses it, Escape clears it then returns focus to the grid), a New host split button and the `segmented` Grid/List control.
  - **Grid:** a breadcrumb, folder cards, then host cards (a 36 px rounded square tinted by `TagColor`, or `field`, holding the kind glyph; the name in SemiBold; `user@host` in `text_dim`; a status dot).
  - **List mode** calls `show_tree`.
  - **Empty state.**
  - **Wiring:** route `home::Action` to the existing handlers (`open_profile`, `handle_sidebar` equivalents, `quick_connect`). Persist `SetView`. `QuickConnect` now focuses this field.
- [ ] **Step 4:** PASS. Screenshots of a fresh install (grid of the 4 seeded sims), an empty library, and a list of 300 hosts (generated `FACTERM_DATA_DIR` fixture), dark and light.
- [ ] **Step 5: Commit.** `feat(ui): Hosts home screen with grid and list`

### Task 8: Panes, notices, status bar

**Files:** Modify `ui/panes.rs`, `app.rs` (the notice banner and the disconnected state), `ui/statusbar.rs`.

**Interfaces:**
- **Produces:**
  - `panes::HEADER_H = 24.0`.
  - The header shows the kind glyph, name, chips (`kit::chip`) and status text. Maximize/Restore and Close icon buttons appear when hovered or focused.
  - `panes::header_buttons_visible(hovered: bool, focused: bool) -> bool`.
  - `PaneEvent` gains `ToggleZoom`.
  - The disconnected state is `panes::idle_card(ui, kind_icon, name, endpoint, error: Option<&str>, t) -> bool` (true means Connect was clicked). Enter still connects.
  - The notice becomes a banner with WARNING glyph, text and X.
  - The status bar uses 24 px and glyphs (CIRCLE dot, ARROWS_DOWN_UP for TFTP, ROBOT for agents, BROADCAST for MultiExec), with the same information and `StatusAction`s.
- [ ] **Step 1: Failing tests:** `header_buttons_visible_rules` (hover or focus → true); the existing panes/statusbar tests still pass (update the expected strings only where the glyphs replace "●").
- [ ] **Step 2:** FAIL. **Step 3:** Implement. **Step 4:** PASS, plus a screenshot of a 4-split tab with MultiExec on and one pane in error.
- [ ] **Step 5: Commit.** `feat(ui): pane headers, idle card, banner, status bar`

### Task 9: Session tree restyle

**Files:** `ui/sidebar.rs`.

**Interfaces:** Rows become 28 px, with a kind glyph, CARET glyphs for folders, a FOLDER glyph, hover/selected fills with RADIUS_S insets of 6 px, and the colour tag as a 3 px rounded bar. The header becomes "Hosts", with FOLDER_PLUS and PLUS icon buttons. The filter uses `kit::search_field`. The context menu items use `kit::menu_item`. Keyboard navigation and drag and drop are unchanged.

- [ ] **Step 1: Failing test:** `ROW_H == 28.0` and `rows()` output unchanged (existing tests). Add `row_rect_insets` for the pure helper `row_fill_rect(row_rect) -> Rect` (shrunk by 6 px horizontally).
- [ ] **Steps 2-4:** FAIL → implement → PASS. Screenshot it beside the terminals, and in Home list mode.
- [ ] **Step 5: Commit.** `feat(ui): restyled session tree`

### Task 10: Settings, session dialog, TFTP and the remaining screens

**Files:** `ui/settings.rs`, `ui/session_dialog.rs`, `ui/tftp.rs`, `ui/ai_panel.rs`, `ui/explorer.rs`, `ui/palette.rs`, `ui/analysis.rs`, `ui/agent.rs`, `ui/dialogs.rs`, plus the import report window in `app.rs`.

**Interfaces:**
- **Settings:** `settings::Section { General, Appearance, Terminal, Ssh, Logging, Ai, Agent, Import }` with `settings::SECTIONS: &[(Section, char, &str)]`. `show` keeps its signature and `Action`s and gains `section: &mut Section` (state on `FactermApp`). It is a 760×520 window with a left list of sections and the selected section on the right. On/off checkboxes become `kit::toggle_row`, and option groups become `kit::segmented`.
- **Session dialog:** the kind becomes `kit::segmented` with `icons::for_kind` glyphs. Field groups get `section_header`s. Advanced options go into `egui::CollapsingHeader` "Advanced".
- **TFTP:** a Running/Stopped status pill, kit toggles and inputs, and per-transfer `ProgressBar`s with radius.
- **The rest:** kit buttons and icons, new radii, no leftover hard-coded colours.

- [ ] **Step 1: Failing tests:**
  - `every_setting_is_in_a_section`: a list of `Settings` field names that the UI edits, mapped to a Section. The test asserts each field from today's settings window appears exactly once, using a `SECTION_FIELDS` table.
  - `sections_have_icons`.
- [ ] **Step 2:** FAIL. **Step 3:** Implement. Grep for `Color32::from_rgb` and `egui::Color32::` literals in `ui/`. Only the terminal palette and `TagColor` may keep literals.
- [ ] **Step 4:** PASS. Screenshots of each Settings section, the session dialog (SSH and Serial), TFTP and the palette, in dark and light.
- [ ] **Step 5: Commit.** `feat(ui): restyled settings, session dialog, TFTP and panels`

### Task 11: Screenshot pass and polish

**Files:** `crates/facterm/src/smoke.rs` (add `FACTERM_SMOKE_THEME=light|dark`, `FACTERM_SMOKE_VIEW=home|home-list|settings:<section>|session:<kind>|tftp` and `FACTERM_SMOKE_TABS=n`), `docs/smoke-checklist.md`, `README.md` (the Features and Shortcuts sections mention the rail and Home).

**Interfaces:** `smoke::View` parsed from the env var. The pure helper `smoke::parse_view(&str) -> Option<View>`.

- [ ] **Step 1: Failing test:** `parse_view_variants` covers every form above, plus garbage → None.
- [ ] **Step 2:** FAIL. **Step 3:** Implement.
- [ ] **Step 4:** Render the full matrix (each view × dark/light) into the scratchpad and inspect every image. Fix every overlap, clipped text, misaligned icon or contrast problem found (each fix with a test when it is logic, or a re-shot image when purely visual).
- [ ] **Step 5:** `cargo test --workspace`, clippy and `cargo fmt --check` all clean. **Commit:** `test(ui): screenshot matrix; docs`
