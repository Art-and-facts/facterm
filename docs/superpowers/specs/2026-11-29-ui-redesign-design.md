# facterm UI redesign: sleek, Termius-style, Phosphor icons

Date: 2026-11-29 · Status: draft for owner approval

## Intent

facterm works, but it looks like a developer tool: a row of plain words across the top, small grey buttons, hard borders and no icons. The owner wants it **sleek, modern and elegant, with Apple-like icons**, laid out **like Termius**. The users are network and infrastructure engineers, who live in it all day, often with hundreds of saved devices (a MobaXterm import can bring 300+). It must look and work the same on macOS, Windows and Linux.

Success: someone opening facterm for the first time sees a polished, calm, native-feeling app. They land on a Hosts screen of cards, connect in one click, and work in full-bleed terminals, with no feature lost and no shortcut changed.

## Goals

1. **A visual system** (colour tokens, type, spacing, corner radii, elevation, motion) applied everywhere: no screen keeps the old look.
2. **Phosphor icons** on every action, tab, rail item, menu entry and empty state. No text-only buttons except dialog actions (OK, Cancel, Connect…).
3. **A Termius-style layout:** an icon rail on the left, a pinned **Hosts** home tab with a card grid, terminal tabs in the title bar row, terminals edge to edge.
4. **Every existing action stays reachable** (see the action map), and every existing keyboard shortcut keeps working.

## Non-goals

- No change to connections, SFTP, TFTP, MultiExec logic, the AI or the MCP connector. This is presentation only, plus the new Hosts screen.
- No new features beyond the Hosts screen (no snippets, no port-forwarding UI, no vaults).
- No custom window frame on Windows or Linux. They keep the native title bar.

## Anti-goals (a failure even if it works)

- Looking like a Termius clone: no Termius name, logo, exact palette or feature names ("Vault", "Keychain").
- Losing density: an engineer with 300 hosts must be able to find one as fast as today (list mode, search, keyboard).
- Mixing styles: a text button beside an icon button, or one icon drawn by the painter next to Phosphor glyphs.
- Any lag: the frame time while idle and while typing in a terminal must not get worse.
- Breaking the 518 tests or any existing shortcut.

## Constraints

- egui/eframe 0.37 and Rust 1.100 (pinned). egui cannot blur, so there is no real "frosted glass": depth comes from layered solid tones and soft shadows.
- Fonts and icons must be redistributable on all three OSes and embedded in the binary: **Inter** (OFL 1.1) for the UI, **JetBrains Mono** (already present) for terminals, **Phosphor** (MIT) as an icon font. The licence texts ship in `assets/fonts/`. Apple's SF Symbols and SF Pro are excluded: their licence forbids use outside Apple platforms.
- No new third-party crate for the icons. The Phosphor TTF (Regular, plus Fill for selected states) is embedded with a small hand-written `icons` module of named codepoints. This avoids depending on a fork kept up for our egui version.
- The CI guard (no openssl-sys / aws-lc-sys) and the four-platform CI stay green.

## Approaches considered

- **A. Restyle only:** new theme, font and icons on the current layout. Safest, but it would not feel like Termius: the toolbar of words stays. Rejected.
- **B. Full Termius-style layout plus the restyle:** rail, Hosts home screen with grid and list, tabs in the title bar, toolbar removed. The biggest change, but the only one that delivers "Termius-like". **Chosen by the owner.**
- **C. Rail plus restyle, no Hosts home screen:** cheaper, but loses the signature of Termius, the card screen you land on. Rejected.

## Design

### 1. Visual system

**Colour tokens** (replacing `theme.rs`'s `Tokens`; dark is the default when the OS is unknown, as today). These are the builder's starting values. Exact hex may move during tuning, but every text/background pair must keep a contrast ratio of at least 4.5:1, and secondary text on surfaces at least 4.5:1 as well. A unit test checks this.

| Token | Dark | Light | Use |
|---|---|---|---|
| `window` | `#15171c` | `#f4f5f7` | behind everything |
| `rail` | `#111317` | `#e9ebef` | icon rail, title-bar row |
| `surface` | `#1b1e24` | `#ffffff` | panels, sidebar, home screen |
| `card` | `#22262e` | `#ffffff` (with border) | host cards, popups, modals |
| `hover` | `#2a2f38` | `#eceef2` | hover fill |
| `selected` | accent at 18% | accent at 12% | selected row/card/tab |
| `border` | `#2a2e36` | `#dfe2e7` | 1 px hairlines, used sparingly |
| `text` | `#e7e9ee` | `#1c1f24` | primary text |
| `text_dim` | `#9aa1ad` | `#5f6672` | secondary text, idle icons |
| `accent` | `#4f8dff` | `#0a62f0` | primary buttons, focus ring, selection |
| `success` | `#32c46a` | `#1f8f4a` | connected |
| `warning` | `#ffa424` | `#a65f00` | connecting, notices |
| `danger` | `#ff5a4f` | `#c8322a` | errors, destructive |
| `multiexec` | `#ff9f2e` | `#c46a00` | MultiExec frame and chip (unchanged meaning) |

The terminal surface stays dark (it follows the terminal colour scheme). Pane headers become `surface`-toned rather than the fixed near-black constants.

**Type:** Inter Regular, Medium and SemiBold. Sizes: 11 (captions, badges), 12.5 (body, lists, tabs), 14 (section titles), 20 (screen titles). Terminals stay JetBrains Mono at the user's size.

**Spacing scale:** 4, 8, 12, 16, 24, 32. **Radii:** 6 (inputs, buttons, tabs), 10 (cards, menus), 14 (modals). **Elevation:** menus, popovers and modals get a soft shadow (egui `Shadow`, blur ~16, 25-35% black in dark mode, 10-12% in light), no hard border in dark mode.

**Motion:** 120 ms ease on hover fills, panel slide and the grid/list switch (egui `animate_bool`). No motion is required for anything to work.

**Components** (one place, `ui/kit.rs`, so every screen uses the same ones):

- `icon_button(icon, tooltip_with_shortcut)`: a 28×28 ghost button, `text_dim` idle, `text` on hover with a `hover` fill, `accent` when toggled on.
- `primary_button`, `secondary_button`, `danger_button`: height 30, radius 6.
- `text_input`: a filled field, radius 6, accent focus ring, optional leading icon (e.g. magnifying glass).
- `segmented(&[options])`: for grid/list, the theme choice, and the session kind in the session dialog.
- `toggle`: an iOS-style switch, replacing on/off checkboxes in Settings.
- `menu_item(icon, label, shortcut)`: used by every context and dropdown menu.
- `badge`, `status_dot`, `chip` (the existing MULTI / AGENT / SIM / LOCAL chips, restyled).
- `card`: radius 10, `card` fill, hover lift (border → accent at 40%).

### 2. Window and title bar

- **macOS:** the content extends under the title bar (`with_fullsize_content_view(true)`, title hidden, transparent title bar). The traffic lights stay. The top row (height 38) is the **tab strip**, with a left inset that keeps clear of the traffic lights (~78 px, and 0 in full screen). Empty space in that row drags the window, and double-clicking it zooms the window, as in any Mac app.
- **Windows/Linux:** the native title bar stays. The tab strip is the first row inside the window.

### 3. Layout

```
┌────┬──────────────────────────────────────────────────────────────┐
│ ●●●│ [⌂] [Default ▾]  ⌁ core-sw1 ● ×   ⌁ lab-r2 ● ×   +▾  ⧉ ⇉ ▣ 🔍 ✦│  ← tab strip (title bar row on macOS)
├────┼──────────────────────────────────────────────────────────────┤
│ ⌂  │                                                              │
│ 🗂  │                  Hosts screen  /  terminal panes             │
│ ⇅  │                                                              │
│ ✦  │                                                              │
│    │                                                              │
│ ⚙  │                                                              │
├────┴──────────────────────────────────────────────────────────────┤
│ ● connected  admin@10.0.0.1:22  SSH        TFTP :69   120×40  2 tabs│  ← status bar (slim, 24)
└───────────────────────────────────────────────────────────────────┘
```

**Icon rail** (52 px, always visible, `rail` tone). From the top:

| Rail item | Phosphor icon (suggested) | Does |
|---|---|---|
| Hosts | `HardDrives` | selects the Hosts home tab |
| Files | `FolderSimple` | toggles the SFTP/sim explorer for the focused pane (disabled with a tooltip when the pane has none, as today) |
| TFTP | `ArrowsDownUp` | opens the TFTP panel; a green dot when the server runs |
| AI assistant | `Sparkle` | toggles the AI panel |
| Agent activity | `Robot` | only when the agent connector is on; badge with the pending count |
| *(bottom)* Settings | `GearSix` | opens Settings |

The selected item has an accent pill behind a **Fill**-weight icon, and every item has a tooltip with its shortcut. The rail is keyboard-reachable (Tab order) and each item has an accessible label.

**Tab strip:**

- From left to right: the pinned **Home** tab (icon only), the **workspace switcher** pill (name ▾, with the agent badge and menu as today), then the terminal tabs. On the right: `+` (click opens a local terminal as today; its ▾ part opens a menu with New SSH / Telnet / Serial / Local / Sim session), then terminal action icons.
- A terminal tab shows its kind icon (`TerminalWindow` local, `HardDrive` SSH, `Plugs` Telnet, `Usb` serial, `Flask` sim), its name, a status dot, a pane count `+n` when split, an AGENT badge, and `×` on hover. Tab drag, the tab context menu and dropping a session from the sidebar onto the strip keep working.
- The terminal action icons are only shown when a terminal tab is active: Split right (`SquareSplitHorizontal`), Split down (`SquareSplitVertical`), MultiExec (`Broadcast`, orange when on), Highlight (`Highlighter`, accent when on), Find (`MagnifyingGlass`).

**Panes:** terminals are edge to edge, with a 1 px divider. The pane header (24 px, `surface` tone, focused pane in `text`, others in `text_dim`) shows the kind icon, name, chips and status. On hover it shows Maximize/Restore (`ArrowsOut`/`ArrowsIn`) and Close (`X`). The MultiExec frame stays.

**Disconnected / failed pane:** a centred card with the kind icon (large, `text_dim`), the session name, `user@host:port`, the last error if any (`danger`), and a primary **Connect** button (Enter still works).

**Notices** (the yellow bar today) become a slim banner under the tab strip, with a `warning` icon, the text, and an `X`.

**Status bar:** a 24 px slim bar with icons, the same information as today.

### 4. Hosts home screen

The pinned Home tab. It replaces the current welcome screen and is what a fresh start shows.

- **Header:** the title "Hosts" plus the count. A search field with a magnifying-glass icon (and `/` focuses it, as the sidebar filter does today). A **New host** primary button with a ▾ split for the kind. The grid/list segmented control.
- **Quick connect** merges into the search: when the text parses as `user@host[:port]` (the existing `QuickTarget` parser), the first result is a highlighted "Connect to admin@10.0.0.1" row, and Enter connects. Cmd+L / Ctrl+Shift+L opens Home and focuses the field. The old toolbar field goes away.
- **Grid mode** (the default on a fresh install or when there are fewer than 60 hosts; the choice is then remembered in `settings.json`):
  - The folder path is a breadcrumb ("All hosts › Lab › Core").
  - Sub-folders come first as folder cards (folder icon, name, host count). Clicking one opens it.
  - Then host cards (~220×72): kind icon in a rounded square tinted by the session's colour tag (or neutral), name (SemiBold), `user@host` (`text_dim`), status dot when open.
  - Double-click or Enter connects. A single click selects. Right-click opens the existing session context menu (connect, edit, duplicate, rename, delete, colour…).
  - Search flattens the view to matching hosts across all folders, each with its folder path in small text.
  - Arrow keys move the selection in the grid, Enter connects, F2 renames, Delete deletes (as in the tree today).
- **List mode:** the existing session tree (folders, drag and drop between folders, colour tags, status dots, keyboard navigation), restyled to the new rows: 28 px rows, icons, hover and selected fills. This is the mode for large inventories, and the default when there are 60 hosts or more.
- **Empty state** (no saved sessions): an icon, one sentence, and two buttons: New host and Local terminal (and "Import MobaXterm sessions…" as a link).

**Host tree beside terminals:** Cmd+B / Ctrl+Shift+S (the existing shortcut) toggles the same list-mode tree as a resizable left panel next to the terminals, so engineers can still drag a session into a split or tab. Its width and visibility are remembered as today.

### 5. Other screens (restyle only, same behaviour)

- **Settings:** a sheet with a left list of sections (General, Appearance, Terminal, SSH and known hosts, Logging, AI, Agent connector, Import), each item with an icon, and the right side showing that section's controls with toggles, segmented controls and inputs from the kit. Every setting that exists today stays and keeps its meaning.
- **Session dialog:** the kind becomes a segmented control with icons. The fields are grouped in sections with headers. Advanced options go in a disclosure.
- **TFTP:** the window becomes a styled panel: status pill (Running/Stopped), folder, address, uploads toggle, and a transfer list with progress bars.
- **AI panel, explorer, palette, analysis, agent windows, import report, dialogs:** kit components, icons, the new type and radii. Same contents.

### 6. Action map (nothing is lost)

| Toolbar today | Where it goes | Shortcut (unchanged) |
|---|---|---|
| Sessions (sidebar) | Host tree panel beside terminals; Hosts on the rail | Cmd+B / Ctrl+Shift+S |
| + Session | Hosts → New host; `+`▾ in the tab strip | Cmd+N / Ctrl+Shift+N |
| Local | `+` in the tab strip; Home empty state | Cmd+T / Ctrl+Shift+T |
| Split right / down | Tab strip icons | Cmd+D, Cmd+Shift+D / Ctrl+Shift+D, Ctrl+Shift+E |
| Maximize | Pane header hover icon | (palette) |
| Files | Rail → Files | Cmd+E / Ctrl+Shift+B |
| Find | Tab strip icon | Cmd+F / Ctrl+Shift+F |
| Highlight | Tab strip icon (toggle) | (palette) |
| TFTP | Rail → TFTP | (palette) |
| MultiExec | Tab strip icon (toggle) | Cmd+Shift+M / Ctrl+Shift+M |
| AI | Rail → AI | Cmd+I / Ctrl+Shift+I |
| Quick connect field | Hosts search field | Cmd+L / Ctrl+Shift+L |
| Settings | Rail → Settings (bottom) | (palette) |

Every action stays in the command palette.

## Decided by the owner

- Approach B (full Termius-style layout plus restyle).
- Phosphor icons.
- Execution: native (implemented in this session), stage by stage with a final whole-branch review and one fix pass, and no Claude attribution in commits.

## Builder's calls (marked as such; the owner can override)

- Exact token hex values, tuned within the contrast rule.
- The exact Phosphor glyph per action where the table says "suggested".
- The 60-host threshold for the default grid/list mode.
- The Hosts rail item goes to the Home tab, and the tree beside terminals stays on Cmd+B.
- Pane-header maximize/close appear on hover only. The focused pane always shows them.
- **Home is not a real tab.** It is one global screen (the library is global), held as a UI flag outside `Workspace.tabs`, so the saved workspace format, tab indices and the agent/MCP code are untouched. Cmd+1…9 / Alt+1…9 and Ctrl+Tab keep addressing terminal tabs only. Ctrl+Tab from Home goes to the workspace's active terminal tab. Moving a tab cannot move Home. Selecting any terminal tab leaves Home. Closing the last terminal tab of a workspace shows Home (as the welcome screen does today).
- **On launch:** Home shows when the active workspace has no terminal tab; otherwise the last active terminal tab shows, as today. "Home selected" is not saved.
- **Highlight, TFTP and Settings become `AppCommand`s with command-palette entries** (they were toolbar-only). The action-map test checks the old `toolbar::Action` list: each one must map to a rail item, tab-strip icon, pane-header icon or palette command.
- **The Cmd+B tree is hidden while Home is active** (Home already shows the hosts). The Home list mode and the side tree are one `SidebarState`, so the selection, filter and open folders are shared.
- The UI font changes from IBM Plex Sans to Inter. Plex and its licence file are removed.

## Verification

- **Unit tests** for the logic the redesign adds: token contrast ratios; icon codepoints map to glyphs present in the embedded font; Home grid layout math (columns from width) and keyboard navigation; search plus quick-connect parsing; default grid/list choice; macOS title-bar inset (normal vs full screen); the action map (every `AppCommand` that had a toolbar button is still reachable from the rail, tab strip, pane header or palette).
- **Screenshots** through the existing smoke hook (`FACTERM_SMOKE_SHOT`): Home grid and list, empty state, a terminal tab with splits and MultiExec, Settings, and the session dialog, in dark and light. They are reviewed by eye at each stage.
- The whole suite, clippy and the four-platform CI stay green.
