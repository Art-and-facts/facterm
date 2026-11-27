# Stage 1 (Skeleton) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Rust facterm that opens a native window on macOS, Linux and Windows with working local-shell terminals, tabs, splits, themes and persisted layout, built and tested by CI on all three OSes.

**Architecture:** A Cargo workspace: crates live in `crates/` at the repo root, next to the Electron code, which stays untouched until stage 7. Session I/O runs on a tokio runtime. Each transport is a task that talks to the UI over two channels: `Control` goes in, `Event` comes out. The terminal grid is an `alacritty_terminal::Term` behind a `parking_lot::Mutex`. The session task feeds it; the egui UI renders it.

**Tech Stack:**
- Rust 1.100 (edition 2024)
- eframe/egui 0.37
- alacritty_terminal 0.26
- portable-pty 0.9
- tokio 1.54
- serde/serde_json
- directories 6
- parking_lot 0.13
- async-trait
- anyhow/thiserror

**Spec:** `docs/superpowers/specs/2026-11-27-facterm-rust-rewrite-design.md`. Visual and behavioral values come from `docs/superpowers/specs/2026-11-27-electron-baseline-spec.md` §9.1 and §9.6.

## Global Constraints

- **Platforms:**
  - macOS 12+ on arm64 and x86_64.
  - Windows 10 1809+ (ConPTY) on x86_64.
  - Linux x86_64, X11 and Wayland.
- CI builds and tests on all three. A task is not done until the CI matrix is green.
- No OpenSSL anywhere in the dependency tree. Check with `cargo tree -i openssl-sys` (expected: "did not match any packages").
- App name `facterm`, data folder from `directories::ProjectDirs::from("", "", "facterm")`.
- Main window: 1480×920, minimum 900×560, title "facterm".
- **Terminal colours:**
  - Background `#0b0c0d`, foreground `#d3d7dc`, selection `#2f5f9a88`.
  - ANSI 0–15: `#1b1d20 #e5766d #7fbf7a #d6b35a #5c9de0 #b58be0 #5fb3c9 #d3d7dc #5d646c #f0928a #9fd69b #e6c97a #82b6ec #c9a8ec #86cbdb #f2f4f6`.
- **Chrome tokens (dark / light):**

  | Token | Dark | Light |
  |---|---|---|
  | background | `#151619` | `#f0f2f4` |
  | foreground | `#d7dbe0` | `#1d232b` |
  | chrome | `#1f2023` | `#e2e6e9` |
  | sidebar | `#1a1b1e` | `#e8ebed` |
  | card | `#212326` | `#ffffff` |
  | border | `#323439` | `#c7ccd1` |
  | muted | `#282a2e` | `#dde0e4` |
  | muted-fg | `#9298a0` | `#5e656e` |
  | accent | `#2b2d31` | `#d7dbe0` |
  | primary | `#498ad4` | `#2066b6` |
  | success | `#57a875` | `#317249` |
  | warning | `#d29d41` | `#985f16` |
  | destructive | `#d25e56` | `#b8372e` |
- Theme setting `system | light | dark`, default `system`. "System" follows OS changes live.
- Embedded fonts: JetBrains Mono (terminal, default 13 px), IBM Plex Sans (UI). Both OFL, with license files committed next to the fonts.
- **Shortcuts:** on macOS, Cmd+key combos belong to the app. On Windows and Linux, Ctrl+Shift+key combos belong to the app. **A bare Ctrl+letter always goes to the shell.**
- Persisted JSON files have a `"version": 1` field and are written atomically (temp file in the same dir, then rename).
- On launch every restored pane is idle until the user presses Enter or clicks Connect. Nothing auto-connects.

## Review Focus

1. **Multibyte UTF-8 split across two reads** (for example `é` = `c3 a9` arriving as two chunks) must render as one `é`, never as two replacement characters. Baseline bug §10.10. Test in Task 4.
2. **Shell exits** (`exit` typed): the pane must show "Session closed" with Reconnect, not hang or panic, and no zombie process may remain. Test in Task 3.
3. **Resize to tiny or zero size** while hidden or minimised must not panic or send a 0×0 resize to the PTY. Clamp to at least 2×1 and skip below 20 px. Test in Task 4 (model) and Task 6 (layout).
4. **Corrupt or future-version `workspaces.json`:** the app starts with an empty workspace, renames the bad file to `workspaces.json.bad-<unix-ts>`, and never overwrites it silently. Test in Task 2.
5. **Large output bursts** (`yes` or `cat` of a big file) must not freeze the UI or grow memory without bound. Scrollback is capped at 10,000 lines and the session task batches reads. Test in Task 4 (cap) and the manual check in Task 7.

---

## File Structure

```
Cargo.toml                      workspace manifest
rust-toolchain.toml             channel = "1.100"
.github/workflows/rust.yml      CI matrix
crates/facterm-core/            model + storage, no UI, no I/O beyond files
  src/lib.rs
  src/transport.rs              Control/Event/TermSize/Transport trait
  src/profile.rs                SessionProfile, SessionKind
  src/layout.rs                 PaneNode tree ops
  src/workspace.rs              Workspace/Tab/WorkspaceState
  src/store.rs                  atomic versioned JSON store
crates/facterm-transports/
  src/lib.rs
  src/local.rs                  LocalTransport (portable-pty)
  src/shell.rs                  default shell detection per OS
crates/facterm-term/
  src/lib.rs
  src/model.rs                  TermModel (alacritty_terminal wrapper)
  src/keys.rs                   key → bytes encoding
  src/view.rs                   egui TerminalView widget
  src/palette.rs                terminal colours
crates/facterm/                 the app binary
  src/main.rs
  src/app.rs                    eframe::App, top-level layout
  src/theme.rs                  tokens, egui Visuals, system-theme follow
  src/fonts.rs                  embedded fonts
  src/session.rs                SessionRuntime: spawns transports, owns TermModel
  src/ui/tabbar.rs
  src/ui/panes.rs               split rendering, dividers, pane header/overlays
  src/shortcuts.rs              app shortcut table + platform modifier rule
  assets/fonts/…
```

---

### Task 1: Workspace, CI and an empty window

**Files:**
- Create:
  - `Cargo.toml`, `rust-toolchain.toml`
  - `crates/*/Cargo.toml` and `src/lib.rs` stubs
  - `crates/facterm/src/main.rs`
  - `.github/workflows/rust.yml`
- Modify: `.gitignore` (add `/target`)

**Interfaces:**
- Produces: crate names `facterm-core`, `facterm-transports`, `facterm-term`, `facterm` (bin `facterm`). Shared versions live in `[workspace.dependencies]`.

- [ ] **Step 1:** Write the workspace manifest with `members = ["crates/*"]`, `resolver = "3"`, and `[workspace.dependencies]` pinned to the Tech Stack versions. Write the `rust-toolchain.toml` with `channel = "1.100"` and components `rustfmt` and `clippy`.
- [ ] **Step 2:** `main.rs` opens an eframe window with the Global Constraints size, minimum size and title, and draws the dark background. Use eframe's default `wgpu` renderer; if that fails on any CI OS, use `glow`, and record the choice in the commit message.
- [ ] **Step 3:** Write `rust.yml`:
  - Jobs run on `ubuntu-24.04`, `macos-14` (arm64), an Intel macOS runner (or `macos-14` cross-building `x86_64-apple-darwin` if no Intel runner is offered) and `windows-2022`.
  - Each job runs `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, and `cargo build --release -p facterm`.
  - The Ubuntu job first installs `libxkbcommon-dev libwayland-dev libx11-dev libxcursor-dev libxrandr-dev libxi-dev libgl1-mesa-dev libudev-dev socat`.
  - A final step runs `cargo tree -i openssl-sys` and fails if it matches.
- [ ] **Step 4:** Run `cargo build && cargo clippy --workspace --all-targets -- -D warnings`. Expected: success. Run `cargo run -p facterm` and see the window appear, then close it.
- [ ] **Step 5:** Commit: `feat: Rust workspace skeleton with CI on macOS, Linux, Windows`. Push the branch and confirm all four CI jobs pass.

### Task 2: Core model and atomic store

**Files:**
- Create: `crates/facterm-core/src/{transport,profile,layout,workspace,store}.rs`
- Test: in-module `#[cfg(test)]` plus `crates/facterm-core/tests/store.rs`

**Interfaces:**
- Produces, in `transport.rs`:
  ```rust
  #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
  pub struct TermSize { pub cols: u16, pub rows: u16, pub px_w: u16, pub px_h: u16 }
  pub enum Control { Input(Vec<u8>), Resize(TermSize), Close }
  pub enum ConnState { Connecting, Connected }
  pub enum Event { Output(Vec<u8>), State(ConnState), Exited { error: Option<String> } }
  #[async_trait] pub trait Transport: Send + 'static {
      async fn run(self: Box<Self>, size: TermSize, ctl: tokio::sync::mpsc::Receiver<Control>, ev: tokio::sync::mpsc::Sender<Event>);
  }
  ```
- Produces, in `profile.rs`:
  - `SessionProfile { id: String, name: String, folder: String, color: Option<TagColor>, kind: SessionKind }`
  - `#[serde(tag = "type", rename_all = "lowercase")] enum SessionKind { Local { shell: Option<String> } }` (later stages add variants)
  - `SessionProfile::local_default() -> SessionProfile`, with id `"local"` and name `"Local terminal"`
- Produces, in `layout.rs`:
  - `PaneId(u64)` (newtype, `Copy`, serde)
  - `enum SplitDir { Row, Col }` (`Row` = side by side)
  - `enum PaneNode { Leaf { pane: PaneId, profile: SessionProfile }, Split { dir: SplitDir, ratio: f32, a: Box<PaneNode>, b: Box<PaneNode> } }`
  - `PaneNode::split(&mut self, target: PaneId, dir: SplitDir, new: PaneId, profile: SessionProfile, fresh_first: bool) -> bool`
  - `PaneNode::remove(self, target: PaneId) -> Option<PaneNode>`
  - `PaneNode::leaves(&self) -> Vec<PaneId>`
  - `PaneNode::rects(&self, area: Rect01) -> Vec<(PaneId, Rect01)>`
  - `PaneNode::set_ratio(&mut self, path: &[bool], ratio: f32)`. The ratio is clamped to [0.08, 0.92].
  - `neighbour(rects: &[(PaneId, Rect01)], from: PaneId, dir: Direction) -> Option<PaneId>`. Uses the baseline §9.6 rule.
  - `Rect01 { x, y, w, h: f32 }`
  - `enum Direction { Left, Right, Up, Down }`
- Produces, in `workspace.rs`:
  - `enum AgentAccess { Off, ReadOnly, Approve, Full }` (default `Off`)
  - `Tab { id: u64, title: Option<String>, root: PaneNode, focused: PaneId, zoomed: Option<PaneId> }`
  - `Workspace { id: u64, name: String, agent_access: AgentAccess, tabs: Vec<Tab>, active_tab: usize }`
  - `WorkspaceState { version: u32, workspaces: Vec<Workspace>, active: usize, next_id: u64 }`
  - `WorkspaceState::default()` gives one workspace named `"Default"` with no tabs.
  - `WorkspaceState::alloc_id(&mut self) -> u64`
- Produces, in `store.rs`:
  - `Store::new(dir: PathBuf) -> Store`
  - `Store::default_dir() -> PathBuf`
  - `Store::load<T: DeserializeOwned + Default + Versioned>(&self, name: &str) -> LoadOutcome<T>`, where `enum LoadOutcome<T> { Loaded(T), Missing(T), Recovered { value: T, moved_to: PathBuf } }`
  - `Store::save<T: Serialize>(&self, name: &str, value: &T) -> anyhow::Result<()>`
  - `trait Versioned { const VERSION: u32; fn version(&self) -> u32; }`

- [ ] **Step 1: Write failing tests** (layout and store):
  - `split_right_puts_new_second`: split leaf 1 Row → `leaves() == [1, 2]` and the ratio is 0.5.
  - `split_fresh_first_puts_new_first`: `leaves() == [2, 1]`.
  - `remove_collapses_to_sibling`: split 1→(1,2), remove 2 → root is `Leaf 1`.
  - `remove_last_returns_none`
  - `rects_row_split_halves`: (0,0,0.5,1) and (0.5,0,0.5,1).
  - `set_ratio_clamps`: 0.99 → 0.92 and 0.0 → 0.08.
  - `neighbour_right_and_none`: in a 2×2 grid, Right from the top-left gives top-right, and Left from the top-left gives None.
  - `save_then_load_roundtrip`: a `WorkspaceState` with 2 tabs comes back equal.
  - `missing_file_returns_default`
  - `corrupt_file_is_moved_aside`: writing `{not json` gives `Recovered`, `moved_to` exists and its name starts with `workspaces.json.bad-`, and the original path no longer exists.
  - `future_version_is_moved_aside`: `{"version": 999, …}` gives `Recovered`.
  - `save_is_atomic`: after save, no `*.tmp` is left in the dir.
- [ ] **Step 2:** Run `cargo test -p facterm-core`. Expected: FAIL to compile (missing items).
- [ ] **Step 3:** Implement the types above. `save` writes `<name>.json.tmp` in the same dir, fsyncs it, then renames it over `<name>.json`. `load` treats a parse error or `version() > T::VERSION` as Recovered. `default_dir()` uses `ProjectDirs::from("", "", "facterm").config_dir()`.
- [ ] **Step 4:** Run `cargo test -p facterm-core`. Expected: all pass.
- [ ] **Step 5:** Commit: `feat(core): transport contract, layout tree, workspace model, atomic store`.

### Task 3: Local shell transport

**Files:**
- Create: `crates/facterm-transports/src/{local,shell}.rs`
- Test: `crates/facterm-transports/tests/local.rs`

**Interfaces:**
- Consumes: `Transport`, `Control`, `Event`, `TermSize` from Task 2.
- Produces:
  - `LocalTransport::new(shell: Option<String>) -> LocalTransport`, which implements `Transport`
  - `default_shell() -> ShellSpec`, where `ShellSpec { program: String, args: Vec<String> }`
  - `available_shells() -> Vec<ShellSpec>`

- [ ] **Step 1: Write failing tests.**
  - `echo_roundtrip`: spawn with size 80×24 and send `Input(b"echo facterm-ok\r")` (on Windows send `"echo facterm-ok\r\n"`). Within 10 s an `Output` chunk containing `facterm-ok` arrives.
  - `exit_emits_exited`: send `exit\r`. Within 10 s `Event::Exited { error: None }` arrives, and no further events follow.
  - `close_kills_child`: send `Control::Close`. `Exited` arrives within 5 s, and `run` returns.
  - `resize_zero_is_clamped`: sending `Resize { cols: 0, rows: 0, .. }` doesn't error, and a later echo still works.
  - `default_shell_rules`, on each OS:
    - Unix: `$SHELL` wins; with `SHELL` unset, macOS gives `/bin/zsh` and Linux gives `/bin/bash` if it exists, else `/bin/sh`.
    - Windows: it gives `pwsh.exe` if on PATH, else `powershell.exe`. It never takes `COMSPEC` first (fixes baseline §10.12).
- [ ] **Step 2:** Run `cargo test -p facterm-transports`. Expected: FAIL.
- [ ] **Step 3:** Implement with `portable_pty::native_pty_system()`. Set env `TERM=xterm-256color` and `COLORTERM=truecolor`. The starting directory is the user's home. The PTY reader runs on a `std::thread` that forwards 64 KiB reads into `ev` with `blocking_send`. The control loop runs in `run`. Clamp resize to at least 2×1. On EOF, `wait()` for the child (no zombies), then send `Exited`.
- [ ] **Step 4:** Run `cargo test -p facterm-transports`. Expected: all pass locally, then on all CI OSes.
- [ ] **Step 5:** Commit: `feat(transports): local PTY transport with per-OS default shell`.

### Task 4: Terminal model and key encoding

**Files:**
- Create: `crates/facterm-term/src/{model,keys,palette}.rs`
- Test: in-module tests

**Interfaces:**
- Consumes: `TermSize`.
- Produces:
  - `TermModel::new(size: TermSize) -> TermModel` (scrollback 10,000)
  - `TermModel::feed(&mut self, bytes: &[u8]) -> Vec<Vec<u8>>`, which returns the replies the terminal must write back (DA, DSR and similar, from `Event::PtyWrite`)
  - `TermModel::resize(&mut self, size: TermSize)`
  - `TermModel::lines_text(&self) -> String`: the whole buffer, trailing whitespace trimmed, joined with `\n`, ending with a single newline (baseline `getBuffer`)
  - `TermModel::screen_text(&self) -> String`
  - `TermModel::title(&self) -> Option<String>`
  - `TermModel::mode(&self) -> TermModeFlags { app_cursor: bool, bracketed_paste: bool, mouse_reporting: bool, alt_screen: bool }`
  - `TermModel::scroll(&mut self, delta_lines: i32)`
  - `TermModel::find(&self, needle: &str, case_sensitive: bool) -> Vec<Match>`, where `Match { line: i32, col_start: usize, col_end: usize }` (the line is in alacritty's `Line` coordinates)
  - `TermModel::term(&self) -> &alacritty_terminal::Term<Listener>`, for rendering
  - `encode_key(key: egui::Key, mods: egui::Modifiers, mode: TermModeFlags) -> Option<Vec<u8>>`
  - `encode_paste(text: &str, mode: TermModeFlags) -> Vec<u8>`
  - `pub const ANSI: [egui::Color32; 16]`, `BG`, `FG`, `SELECTION`, taken from Global Constraints

- [ ] **Step 1: Write failing tests.**
  - `feed_plain_text`: `"hello\r\nworld"` gives `screen_text()` starting with `"hello\nworld"`.
  - `utf8_split_across_feeds`: feed `[0xc3]` then `[0xa9]` gives screen text containing `é` and no `\u{fffd}`.
  - `scrollback_capped`: feed 12,000 numbered lines; `lines_text().lines().count() <= 10_000 + 24`.
  - `da_reply`: feed `"\x1b[c"` and `feed` returns a non-empty reply starting with `\x1b[?`.
  - `title_osc`: `"\x1b]0;router1\x07"` gives `title() == Some("router1")`.
  - `resize_zero_is_safe`: resizing to 0×0 doesn't panic, and the size becomes at least 2×1.
  - `find_matches`: after `"foo bar foo"`, `find("foo", true).len() == 2`.
  - `keys`: Enter → `\r`; Backspace → `\x7f`; Tab → `\t`; Shift+Tab → `\x1b[Z`; Up → `\x1b[A`; Up with app_cursor → `\x1bOA`; Home → `\x1b[H`; Delete → `\x1b[3~`; PageUp → `\x1b[5~`; F1 → `\x1bOP`; F5 → `\x1b[15~`; Ctrl+C → `\x03`; Ctrl+[ → `\x1b`; Alt+x → `\x1bx`; Escape → `\x1b`. On macOS, Cmd+C → `None`, because the app owns it.
  - `paste_bracketed`: with bracketed_paste on, `"a\nb"` gives `\x1b[200~a\rb\x1b[201~`; with it off, `"a\nb"` gives `a\rb`.
- [ ] **Step 2:** Run `cargo test -p facterm-term`. Expected: FAIL.
- [ ] **Step 3:** Implement `TermModel` over `alacritty_terminal::Term` with `vte::ansi::Processor`. The processor keeps state between `feed` calls, which is what fixes the UTF-8 split. `Listener` collects `PtyWrite` and `Title` events into a `RefCell`/`Vec` drained by `feed`. Plain text input does not go through `encode_key`: it comes from egui `Event::Text`.
- [ ] **Step 4:** Run `cargo test -p facterm-term`. Expected: all pass.
- [ ] **Step 5:** Commit: `feat(term): alacritty-backed terminal model and xterm key encoding`.

### Task 5: Session runtime and terminal widget

**Files:**
- Create:
  - `crates/facterm/src/session.rs`
  - `crates/facterm-term/src/view.rs`
  - `crates/facterm/src/fonts.rs`
  - `crates/facterm/assets/fonts/` (JetBrains Mono Regular/Bold and IBM Plex Sans Regular/Medium, with OFL texts)
- Test: `crates/facterm/src/session.rs` tests

**Interfaces:**
- Consumes: `LocalTransport` (Task 3), `TermModel` and `encode_*` (Task 4), `Control`/`Event` (Task 2).
- Produces:
  - `enum PaneStatus { Idle, Connecting, Connected, Closed, Error(String) }`
  - `SessionRuntime::new(rt: tokio::runtime::Handle, ctx: egui::Context) -> SessionRuntime`
  - `SessionRuntime::start(&mut self, pane: PaneId, profile: &SessionProfile, size: TermSize)`
  - `SessionRuntime::input(&self, pane: PaneId, bytes: Vec<u8>)`
  - `SessionRuntime::resize(&self, pane: PaneId, size: TermSize)`
  - `SessionRuntime::close(&mut self, pane: PaneId)`
  - `SessionRuntime::status(&self, pane: PaneId) -> PaneStatus`
  - `SessionRuntime::model(&self, pane: PaneId) -> Option<Arc<Mutex<TermModel>>>`
  - `TerminalView::new(model: &Arc<Mutex<TermModel>>, font_size: f32, focused: bool)`, which implements `egui::Widget` and returns `TerminalResponse { input: Vec<u8>, resized: Option<TermSize>, copy: Option<String> }`
  - `install_fonts(ctx: &egui::Context)`, registering families `"mono"` and `"ui"`

- [ ] **Step 1: Write failing tests.**
  - `runtime_echo_updates_model`: with a headless `egui::Context::default()`, start a Local pane and send `echo rt-ok\r`. Within 10 s, `model(pane).lock().screen_text()` contains `rt-ok`, and status is `Connected`.
  - `runtime_exit_sets_closed`: after `exit\r`, status becomes `Closed` within 10 s.
  - `replies_are_written_back`: the shell runs `printf '\033[c'`, the model answers DA, and the session stays Connected without stray characters on screen. Unix only; Windows is skipped with `#[cfg(unix)]`.
- [ ] **Step 2:** Run `cargo test -p facterm`. Expected: FAIL.
- [ ] **Step 3:** Implement `SessionRuntime`.
  - Each pane gets a tokio task that drains `Event::Output`. It coalesces everything already queued (`try_recv` loop) into one `feed` call under the lock, writes any replies back as `Control::Input`, and then calls `ctx.request_repaint()` at most once per batch.
  - `Exited { error: None }` gives `Closed`; `Exited { error: Some(e) }` gives `Error(e)`.
- [ ] **Step 4:** Implement `TerminalView`.
  - Cell size comes from the `"mono"` font's glyph advance and row height.
  - Paint one background rect per run of identical background colour, then the text per row. Bold, italic, underline, inverse and 256/true colour come from the cell flags.
  - Cursor: block when focused, hollow otherwise.
  - Selection is a mouse drag in cell coordinates; double-click selects a word. Copy goes through the platform copy shortcut (Global Constraints rule) and the context menu.
  - The mouse wheel scrolls the scrollback unless `mouse_reporting` is on.
  - Report `resized` only when the size in cells changes and the area is at least 20 px in both directions.
  - Keyboard input goes through `encode_key`, `Event::Text` and `Event::Paste` (through `encode_paste`). Skip keys the shortcut table claims (Task 6).
  - Use `egui::Event::Ime` for composition.
- [ ] **Step 5:** Run `cargo test -p facterm`. Expected: pass. Wire a single full-window pane in `app.rs` and run `cargo run -p facterm`, then check by hand: `ls --color`, `vim` (alt screen, arrows), `htop` or `top`, a UTF-8 file, window resize. All must render correctly.
- [ ] **Step 6:** Commit: `feat: session runtime and egui terminal widget (single local pane)`.

### Task 6: Tabs, splits, focus and shortcuts

**Files:**
- Create: `crates/facterm/src/ui/{tabbar,panes}.rs`, `crates/facterm/src/shortcuts.rs`
- Modify: `crates/facterm/src/app.rs`
- Test: `crates/facterm/src/shortcuts.rs` tests

**Interfaces:**
- Consumes: the layout ops (Task 2), `SessionRuntime` and `TerminalView` (Task 5).
- Produces:
  - `enum AppCommand { NewLocalTab, SplitRight, SplitDown, ClosePane, CloseTab, NextTab, PrevTab, GotoTab(usize), Focus(Direction), ToggleZoom, FontBigger, FontSmaller, FontReset, Copy, Paste, Find, Clear }`
  - `match_shortcut(key: egui::Key, mods: egui::Modifiers, os: Os) -> Option<AppCommand>`
  - `enum Os { Mac, Other }`
  - `Os::current() -> Os`

- [ ] **Step 1: Write failing tests** for `match_shortcut`, from the baseline table:
  - **Mac:**
    - Cmd+T NewLocalTab
    - Cmd+D SplitRight
    - Cmd+Shift+D SplitDown
    - Cmd+W ClosePane
    - Cmd+Shift+W CloseTab
    - Cmd+1..9 GotoTab(0..8)
    - Cmd+Alt+Arrow Focus
    - Cmd+= / Cmd+- / Cmd+0 font
    - Cmd+C / Cmd+V Copy/Paste
    - Cmd+F Find
    - Cmd+K Clear
    - Ctrl+Tab / Ctrl+Shift+Tab Next/PrevTab
  - **Other:**
    - Ctrl+Shift+T NewLocalTab
    - Ctrl+Shift+D SplitRight
    - Ctrl+Shift+E SplitDown
    - Ctrl+Shift+W ClosePane
    - Ctrl+Shift+Q CloseTab
    - Alt+1..9 GotoTab
    - Ctrl+Alt+Arrow Focus
    - Ctrl+Shift+C / Ctrl+Shift+V Copy/Paste
    - Ctrl+Shift+F Find
    - Ctrl+Shift+K Clear
    - Ctrl+Tab NextTab
  - **Negative test `bare_ctrl_letters_go_to_shell`:** on `Os::Other`, every Ctrl+A..Z with no Shift gives `None`, and on `Os::Mac` every Ctrl+letter gives `None`.
- [ ] **Step 2:** Run `cargo test -p facterm shortcuts`. Expected: FAIL.
- [ ] **Step 3:** Implement `match_shortcut`. In `app.rs`, consume matched shortcuts from egui input before the terminal sees them (`ctx.input_mut(|i| i.consume_key(..))`).
- [ ] **Step 4:** Implement the tab bar: 32 px, chrome colour, title = model title or profile name, close ✕, middle-click closes, `+` button = NewLocalTab. Implement the pane area, following baseline §9.6:
  - Rects from `PaneNode::rects`.
  - Dividers: 6 px hit area, 1 px line; drag sets the clamped ratio; double-click resets to 0.5.
  - Pane header (20 px) only when the tab has more than one pane and is not zoomed.
  - Active pane: 1 px primary ring.
  - Overlays: Idle (Connect button, Enter connects), Connecting, and Closed/Error chip with Reconnect (Enter).
  - Closing the last pane closes the tab.
  - Welcome screen when there are no tabs, with a "Local terminal" button.
  - All panes in all tabs stay alive when hidden.
- [ ] **Step 5:** Run `cargo test --workspace`. Expected: pass. Check by hand: create 3 tabs, split right and down, drag a divider, move focus with the keys, zoom, close panes, then type `exit` in a pane and press Enter to reconnect.
- [ ] **Step 6:** Commit: `feat: tabs, split panes, focus movement and platform shortcuts`.

### Task 7: Themes and persisted layout

**Files:**
- Create: `crates/facterm/src/theme.rs`, `crates/facterm/src/settings.rs`
- Modify: `crates/facterm/src/app.rs`
- Test: `theme.rs` and `settings.rs` tests

**Interfaces:**
- Consumes: `Store` and `WorkspaceState` (Task 2).
- Produces:
  - `enum ThemePref { System, Light, Dark }`
  - `Tokens` (the Global Constraints table as `Color32` fields)
  - `tokens(dark: bool) -> Tokens`
  - `apply(ctx, &Tokens)`
  - `resolve(pref: ThemePref, os_dark: Option<bool>) -> bool`. `None` means unknown, which counts as dark.
  - `Settings { version: u32, theme: ThemePref, font_size: f32 }` (font size default 13.0, clamped 8–32), saved as `settings.json`

- [ ] **Step 1: Write failing tests.**
  - `resolve_rules`: `System` with `Some(false)` gives light; `System` with `None` gives dark; `Light`/`Dark` override.
  - `toggle_from_system_flips_effective`: the toggle sets an explicit pref opposite to the current effective theme (fixes baseline §10.5).
  - `settings_roundtrip_and_clamp`
- [ ] **Step 2:** Run `cargo test -p facterm theme settings`. Expected: FAIL.
- [ ] **Step 3:** Implement `theme.rs`. Read the OS theme each frame from `ctx.input(|i| i.raw.system_theme)` so OS changes apply live. Then wire persistence in `app.rs`:
  - Load `workspaces.json` at startup; every restored pane is `Idle`.
  - Save, debounced 300 ms after any layout or tab change, and on exit (`eframe::App::on_exit`).
  - Settings save immediately.
  - A `Recovered` outcome shows a dismissible notice: "Your saved layout could not be read and was moved to <path>."
- [ ] **Step 4:** Run `cargo test --workspace`. Expected: pass. Check by hand:
  - Toggle the theme and switch the OS appearance while running.
  - Quit with 2 tabs and splits, relaunch: the layout is restored and the panes are Idle; Enter connects.
  - Corrupt `workspaces.json` by hand and relaunch: the notice appears and the `.bad-` file exists.
  - Run `yes | head -c 50000000` in a pane: the UI stays responsive and memory settles.
- [ ] **Step 5:** Commit: `feat: light/dark/system themes and persisted workspace layout`. Push, and confirm CI is green on all four jobs.
