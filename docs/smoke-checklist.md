# facterm smoke checklist

Run this on each OS (macOS, Windows, Linux) before a release, using the packaged build. Note the OS, version and any failure next to its line.

## Install and start
- [ ] The package installs. The app starts from the Start menu, Launchpad or desktop entry, and shows the facterm icon (the "&_" logo) in the Dock / taskbar / window list; on macOS it is a rounded tile with margins, like other apps.
- [ ] **macOS:** facterm → About facterm opens the About panel with the icon, the version, the GitHub link (opens in the browser) and "Made with ♥".
- [ ] Fresh install: the **Simulated Lab** folder holds 4 sample sessions.
- [ ] Theme: System, Light and Dark all apply at once (Settings).

## Session types
- [ ] **Local shell:** opens the default shell (PowerShell on Windows, `$SHELL` elsewhere). `vim`/`htop` render, and resizing the window reflows.
- [ ] **SSH, password:** connects. A wrong password asks again in the terminal, and the host key prompt appears once.
- [ ] **SSH, key file** with `~/…` and **SSH agent** (Pageant / OpenSSH agent on Windows).
- [ ] **SSH with a jump host**, and **SSH through a SOCKS5 proxy**.
- [ ] **SFTP explorer:** list, upload by drag and drop, download a folder, rename, delete, "cd here".
- [ ] **Telnet** to a switch: login and `show` commands, with the right newline.
- [ ] **Serial** with a USB console cable: the port is listed first, 9600 8N1 works, Send BREAK works. On Linux, a missing `dialout` group gives the explanation.
- [ ] **Simulated Linux** (`ls`, `cat`, `ping`, Ctrl+C, Tab) and **simulated Cisco** (`en`, `conf t`, `int gi1/0/1`, `sh ip int br`, `| include`).

## Window and Hosts screen
- [ ] **macOS:** the tabs sit in the title bar beside the traffic lights; dragging empty space moves the window, double-click zooms, and nothing hides under the lights (also in full screen); the title row is one surface, with no line through it.
- [ ] The sidebar button next to Home hides and shows the sessions sidebar, the button in the sidebar header hides it, and neither shows on Hosts.
- [ ] With many tabs, shrinking the window keeps the active tab fully visible.
- [ ] **Windows/Linux:** the native title bar is kept; the tab strip is the first row.
- [ ] **Hosts:** cards by folder, breadcrumb, grid/list switch (remembered), search, and `admin@10.0.0.1:2222` + Enter connects. Arrows, Enter, F2, Delete/⌫, Cmd+↑ (Ctrl+↑) and Escape work; with a dialog open, Home ignores keys.
- [ ] **Rail:** every icon has a tooltip; Files is dimmed without SFTP; TFTP shows a green dot while running; Agent appears only with the connector on.
- [ ] **Narrow window (900 px) with 12 tabs:** tabs shrink then scroll, the active tab stays visible, `+` never hides.
- [ ] **Light and dark:** every screen is readable in both (Settings → Appearance).

## Terminal and layout
- [ ] Split right and down, maximize, and close a pane. Drag tabs to reorder; the tab menu works (rename, colour).
- [ ] Drag a pane header onto another pane's edge, its middle, and the tab strip. Sessions stay connected.
- [ ] Close a split tab, then reopen it (Cmd+Shift+T, Ctrl+Alt+Shift+T).
- [ ] All tabs (Cmd+Shift+O, Ctrl+Shift+O): live pictures, arrows and Enter, typing filters.
- [ ] `exit` in a tab you are not looking at: a card appears, clicking it goes there, and the bell lists it.
- [ ] Copy and paste: Cmd+C/V on macOS, Ctrl+Shift+C/V elsewhere. Ctrl+C still interrupts the shell. Pasting two lines on a Cisco device asks first.
- [ ] Cmd/Ctrl+click opens a link; the scrollbar drags; "Back to bottom" works.
- [ ] Terminal colour schemes apply at once, in the light and the dark interface.
- [ ] Find, font size, and Export output.
- [ ] Highlighting on and off, with the Network scheme on Cisco output.
- [ ] **MultiExec:** typing reaches every pane of the workspace. Excluding one pane via its chip works, and other workspaces get nothing.
- [ ] **Logging:** a log file appears in the folder with the templated name, as plain text.
- [ ] **Workspaces:** create, rename, switch (sessions stay connected) and close (asks first). Restart restores the tabs, idle until Enter.
- [ ] Command palette: open a session, a tab, a workspace and a command.

## TFTP
- [ ] Start the server, then from a device or the OS client: `get` a file, and `put` a file with uploads on. Progress shows in the TFTP window.

## Imports
- [ ] **Electron app import:** sessions, passwords (they connect without asking) and AI settings.
- [ ] **MobaXterm import** of a real `.mxtsessions`: folders under MobaXterm/, SSH/Telnet/serial correct, other types grey. The report lists anything not mapped.

## AI
- [ ] AI panel with a real key: ask about the session, Insert (not run), Run (asks first).
- [ ] Quick scan on `show ip interface brief`, and Analyze.
- [ ] A wrong key gives a readable error.

## MCP agents
- [ ] Share a workspace as **Read-only** and turn on the connector. From Claude Code: `claude mcp add facterm -- <path to facterm> mcp`, list panes, read output; sending input is refused.
- [ ] **Approve:** an agent `run_command` shows the banner. Allow runs it exactly; Deny sends nothing.
- [ ] **Full:** the AGENT chip shows, and commands run at once.
- [ ] **Disconnect agents** in the status bar stops the connector and denies anything waiting.
- [ ] With facterm closed, `facterm mcp` answers "facterm is not running…".
