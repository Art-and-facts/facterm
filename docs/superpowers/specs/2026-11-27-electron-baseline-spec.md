# facterm: behavioral spec for a Rust/egui rewrite

**Source:** `/Users/wss/Documents/Projects/facterm/src`, about 9,500 lines, plus `README.md`. I read every source file. `node_modules` is not installed, so the electron-store/conf encryption details in §1.6 come from my knowledge of electron-store 8 / conf 10 and still need checking.

**Electron baseline the rewrite must match:**
- Main window: 1480×920, minimum 900×560, title "facterm", background `#17191c`.
- macOS: hidden-inset title bar, traffic lights at (14,12). The toolbar starts 84px from the left and doubles as the window drag region.
- External links open in the system browser.
- When all windows close: close every session, then quit unless on macOS.
- AppUserModelId `com.facterm.app`.
- Icon: `resources/icon.png`.

Items marked **BUG** or **HALF** are defects or unfinished work found while reading. They are collected again in §10.

---

## 1. Data model and persistence

### 1.1 SessionProfile (`shared/types.ts`)

| field | type | notes |
|---|---|---|
| id | string | Hex id (`randomBytes(8)`) for seeded/normalized profiles; `crypto.randomUUID()` for profiles made in the dialog; literal `"local"` for the ad-hoc local shell; `"quick-<uuid>"` for quick-connect |
| name | string | |
| type | `ssh` \| `local` \| `sim` | |
| folder | string | Slash-separated path such as `Production/EU`. `""` means root |
| host | string | For sim, display only, but the sim uses it as its IP if it is an IPv4 address |
| port | number | Default 22. The local profile uses 0 |
| username | string | |
| authMethod | `password` \| `privateKey` \| `agent` | Default `password` |
| password? / privateKeyPath? / passphrase? | string | Secrets |
| flavor? | `linux` \| `cisco` | sim only. Cleared (undefined) on save for non-sim types |
| color? | key of TAG_COLORS | |

**Defaults applied on load** (`store.normalize`, for v0.1 data that was SSH-only):
- id: random 16-hex
- name: `name ?? host ?? "session"`
- type `ssh`, folder `""`, host `""`, port 22, username `""`, authMethod `password`

**TAG_COLORS:**

| key | hex |
|---|---|
| red | #c0504d |
| amber | #c38a2e |
| green | #4f9a6a |
| blue | #4a8fd6 |
| violet | #8a74c9 |
| gray | #7b828c |

**Special profiles:**
- `localProfile()`: `{id:'local', name:'Local shell', type:'local', folder:'', host:'localhost', port:0, username:'', authMethod:'password'}`.
- Quick connect parses `^(?:([^@\s]+)@)?([^:\s@]+)(?::(\d{1,5}))?$` (trimmed) into `{id:'quick-'+uuid, name:host, type:'ssh', host, port: given or 22, username: user or '', authMethod:'password'}`.
  - No IPv6 support and no port range check (**BUG**, minor).
  - Quick-connect profiles are never saved to the library.

### 1.2 Folders

- `folders: string[]` holds full paths. Every ancestor is always added (`folderAncestors("a/b/c") = ["a","a/b","a/b/c"]`).
- **saveProfile:** upsert by id, then add the folder's ancestors.
- **moveProfile(id, folder):** set the folder, then add its ancestors.
- **createFolder(path):** add the path plus its ancestors.
- **renameFolder(from, to):** remap every profile.folder and every folder entry. Exact `from` becomes `to`; a `from/` prefix becomes `to/`. Recompute ancestors and dedupe, so a rename onto an existing name merges.
- **deleteFolder(path):** profiles in the folder or any subfolder move to the *parent* of the deleted folder (one level up, not their own parent). The folder and all subfolders are removed. Sessions are never deleted with a folder.
- New-folder and rename names replace `/` with `-`.
- The SessionDialog normalizes the folder by splitting on `/`, trimming each part, dropping empties, and re-joining.

### 1.3 AI settings

```
AiSettings { provider: 'openai'|'anthropic'|'gemini'|'local', apiKey: string, model: string, baseUrl?: string /* local only */ }
```

`ChatMessage {role:'user'|'assistant'|'system', content}`.

### 1.4 Runtime types

| type | shape |
|---|---|
| SessionStatus | `connecting \| connected \| closed \| error` |
| PaneStatus | adds `idle` |
| FsInfo | `{available, label:'SFTP'\|'LOCAL'\|'SIM', simulated, sep:'/'\|'\\', home}` |
| FileEntry | `{name, type:'dir'\|'file' (symlinks resolved), link:bool, size, mtime(ms), mode:"drwxr-xr-x" style, owner}` |
| TransferEvent | `{id, sessionId, name, direction:'up'\|'down', transferred, total, state:'active'\|'done'\|'error', error?}` |
| DeviceAnalysis | `{vendor, model, osVersion, hostname, interfaces:[{name, status:'up'\|'down'\|'admin-down'\|'unknown', ipAddress\|null, description\|null}], neighbors:[{localPort, remoteDevice, remotePort}], notes:string[]}` |

### 1.5 Where things are stored

**userData directory** (`main/userData.ts`):
- Pinned to `<appData>/netpet`, the app's former name, so old data keeps loading.
  - macOS: `~/Library/Application Support/netpet`
  - Windows: `%APPDATA%\netpet`
  - Linux: `$XDG_CONFIG_HOME` or `~/.config/netpet`
- The env var `FACTERM_USER_DATA` overrides it (used for test runs).

**Encrypted store** (`main/store.ts`, electron-store):
- File: `<userData>/netpet-config.json`
- `encryptionKey: 'netpet-local-v1'`, hard-coded in the source, so this is obfuscation, not real security.
- Schema and defaults:

```
profiles: Partial<SessionProfile>[]   default []   (passwords/passphrases stored here)
folders: string[]                     default []
seeded: boolean                       default false
knownHosts: Record<"host:port", "SHA256:<b64>">  default {}
aiSettings: AiSettings | null         default null
encryptionSeed: string                default random 16-byte hex. UNUSED (HALF)
```

- **First-run seeding:** happens on `getLibrary()` when `seeded` is false. It appends four sim profiles to the existing ones, appends folder `Simulated Lab`, and sets `seeded = true`. Deleting the seeds never re-seeds. Each seed has port 22, authMethod password, color `amber`, and a random hex id.

| name | host | flavor | username |
|---|---|---|---|
| web-01 | 10.20.0.11 | linux | admin |
| db-01 | 10.20.0.21 | linux | admin |
| core-sw-01 | 10.20.0.2 | cisco | netops |
| edge-rtr-01 | 10.20.0.1 | cisco | netops |

- **API:** `getLibrary() -> {profiles (normalized), folders}`; `setLibrary` overwrites both arrays in full; `get/setKnownHost`; `get/saveAiSettings`.
- The renderer holds full profiles, passwords included, in memory and writes back the whole library after every library mutation.

**Renderer localStorage** (Chromium LevelDB under userData; a Rust app cannot practically migrate it):

| key | content |
|---|---|
| `facterm.ui.v1` | `{sidebar:true, sidebarW:248, explorerW:340, ai:false, fontSize:13, highlight:true, theme:'system'}`. Saved on every ui change. Transient `palette`, `find` and `sessionDialog` are excluded and reset on load |
| `facterm.workspace.v1` | `{tabs: Tab[], panes: {[paneId]: {id, profile /* password & passphrase stripped */}}, activeTab}`. Written with a 300ms debounce whenever tabs, panes or activeTab change, and only after `loaded` |
| `facterm.expanded.v1` | JSON array of the sidebar folder paths that are expanded |

**Tab and layout shapes:**
- `Tab = {id, root: LayoutNode, active: paneId, explorer: bool, zoom: paneId|null}`
- `LayoutNode = {t:'leaf', pane} | {t:'split', id, dir:'row'|'col', ratio, a, b}`
  - `row` means side by side: `a` on the left, width = w×ratio.
  - `col` means stacked: `a` on top.

**Workspace restore:**
- For each saved pane, use the library profile with the same id (it has credentials and the latest edits); otherwise use the saved snapshot.
- SSH panes: `started=false`, `status='idle'`; they do not auto-connect.
- Other panes: `started=true`, `status='connecting'`; they auto-connect.
- Drop any tab with a leaf missing from the panes map.
- activeTab = the saved one if it still exists, else the first tab.
- A parse error means starting with an empty workspace.

### 1.6 Encryption scheme (from conf v10 memory; verify)

- **File bytes:** `IV(16 random bytes) || ":" || AES-256-CBC(PKCS7, key, IV, utf8(JSON.stringify(store, null, '\t')))`.
- **Key:** `PBKDF2-HMAC-SHA512(password = "netpet-local-v1", salt = utf8(Buffer(IV).toString('utf8')), iterations = 10000, len = 32)`.
  - The salt is the IV decoded as lossy UTF-8 and re-encoded. Invalid bytes become U+FFFD (EF BF BD). Rust's `String::from_utf8_lossy(iv).as_bytes()` should match, since both follow WHATWG maximal-subpart replacement.
- **Decrypt:** `iv = data[0..16]`, `ciphertext = data[17..]` (byte 16 is ':').
- If decryption fails, conf falls back to treating the file as plain JSON.
- When rewriting, read this format and keep the same file name and key so existing users keep their data. Ideally migrate to OS keychain storage.

---

## 2. SSH (`main/ssh.ts`, ssh2)

**Connect config:**
- host, port, username
- `readyTimeout` 20000ms, `keepaliveInterval` 15000ms
- `tryKeyboard: true`, `hostHash: 'sha256'`

**Auth selection, in order:**
1. `privateKey` with a non-empty `privateKeyPath`: read the file (no `~` expansion, **BUG**: the dialog placeholder suggests `~/.ssh/id_ed25519`, which gives ENOENT). Add `passphrase` if set.
2. `agent`: use `SSH_AUTH_SOCK`. If it is unset, fail with "SSH_AUTH_SOCK is not set: no SSH agent is running." There is no Pageant support on Windows.
3. Otherwise, if `password` is set, use password auth.
4. Keyboard-interactive is always offered.

Setup exceptions (for example a missing key file) are reported asynchronously through `fail()`.

**Keyboard-interactive:**
- If `instructions` is non-empty, print it with CRLF line endings plus CRLF.
- For each prompt item:
  - If the profile has a password, the prompt matches `/pass(word|code)/i`, and this is the first answer, auto-answer with the stored password.
  - Otherwise ask in the terminal. Print the prompt (CRLF-converted) and switch the pane into "prompt mode": while it is active, all terminal input goes to the prompt instead of the channel.
    - CR or LF: print CRLF and submit.
    - DEL (0x7f) or BS: remove the last character; if `echo`, print `\b \b`.
    - Characters ≥ ' ': append; echo only if `item.echo`.
    - Other control characters are ignored.
- Answers go back to the server in order.

**Host-key TOFU:**
- Key `"${host}:${port}"`.
- Fingerprint `SHA256:` + base64(sha256 of the raw host key blob) with trailing `=` removed (the same format as OpenSSH).
- Unknown host: store it immediately, before auth completes, print yellow `\x1b[33mNew host key trusted on first use: <fp>\x1b[0m\r\n`, and accept.
- Match: accept.
- Mismatch: reject. The error becomes `HOST KEY CHANGED for host:port. Expected <old>, got <new>. Connection refused: this may be a man-in-the-middle attack.`
- **HALF:** there is no UI to view, clear or replace known hosts.

**Lifecycle and output:**
- Emit status `connecting`, then print dim `\x1b[2mConnecting to user@host:port …\x1b[0m\r\n`.
- A server `banner` is printed with CRLF line endings.
- On ready, open a shell with `{cols, rows, term:'xterm-256color'}` from the pane's current xterm size. When the channel opens, emit status `connected`.
- Channel stdout and stderr are both decoded with `toString('utf8')` per chunk and sent as terminal data. **BUG:** a multibyte character split across chunks is corrupted. Use a streaming decoder.
- Channel close: status `closed` (once).
- Client `error`: print red `\r\n\x1b[31m<msg>\x1b[0m\r\n`, status `error` with that message, end the client. The message is the host-key message when that caused it.
- Client `close` without an earlier error: status `closed`.

**Resize:** `channel.setWindow(rows, cols, 0, 0)`.

**Close:** end the channel and the client. No events after an explicit close.

**SFTP backend:**
- Created lazily on the first file call, on the same connection, and only once the shell channel exists (otherwise there is no file view).
- The promise is cached; on failure it is reset so the next call retries.

**Reconnect** is driven by the renderer; there is no auto-reconnect:
- Triggers: the Reconnect command, tab/pane menus, or Enter in a closed/error pane.
- Bumps `pane.attempt`, which closes the old session and opens a new one with a new UUID session id.
- Prints a dim `\r\n── reconnecting ──\r\n` line into the same terminal, keeping scrollback.
- Restored SSH panes stay `idle` and show a "Not connected [Connect]" overlay.
- **BUG:** Enter does *not* connect an idle pane, only closed/error panes. The README claims Enter works.

---

## 3. Local shell (`main/pty.ts`, node-pty)

**Shell selection:**
- Windows: `%COMSPEC%`, else `powershell.exe`. COMSPEC is nearly always set, so this is effectively cmd.exe; probably unintended.
- Elsewhere: `$SHELL` if that file exists, else `/bin/zsh`. Linux machines without zsh break.

**Spawn settings:**
- Args: `['-l']` (login shell) on non-Windows, none on Windows.
- Terminal name `xterm-256color`; cols and rows from the pane.
- cwd: home directory.
- env: the parent environment plus `TERM_PROGRAM=facterm`, `COLORTERM=truecolor`.

**Status:** `connected` immediately after spawn; process exit gives `closed`. Resize errors after exit are ignored. Close kills the process.

**File backend:** the local filesystem (§5).

**Other notes:**
- The Electron build has a workaround that chmods node-pty's `spawn-helper` to 0755; it is irrelevant in Rust.
- New local tabs start with the explorer *off*: `hasExplorer` is true only for ssh and non-cisco sim. The user can toggle it on.

---

## 4. Simulated sessions (`main/sim/*`)

Nothing touches the network or the real disk, except explorer upload/download, which read and write real local files.

### 4.1 Session driver (`sim/session.ts`): a line editor shared by both sims

**Boot:**
- Status `connecting` immediately.
- After 350ms: status `connected`, print the banner, print the prompt.
- Initial width is `cols`; resize updates cols only (used by `ls` column layout).

**Output:** the `io.write` helper converts `\r?\n` to `\r\n`. Clear sends `\x1b[2J\x1b[3J\x1b[H`.

**Editing state:** `buf`, `pos`, `busy`, and a session history with consecutive duplicates skipped.

**Redraw:** `\r\x1b[2K` + prompt + buf, then `\x1b[<n>D` to move the cursor back to `pos`.

**Keys:**

| input | action |
|---|---|
| CR / LF | Print CRLF. Non-blank lines are pushed to history unless equal to the last entry; history index resets. Blank lines just reprint the prompt. Otherwise set `busy` and run the line |
| DEL / BS | Delete the character before the cursor, redraw |
| ^C | Print `^C\r\n`, interrupt the interpreter, clear `busy`, print the prompt. This is the only key accepted while busy |
| ^D | If buf is empty, print "logout\n" then exit (`\r\nlogout\r\n`, status `closed`). Otherwise ignored |
| ^L | Clear screen and redraw |
| ^U | Delete from line start to cursor |
| ^A / ^E | Cursor to start / end |
| ^K | Delete from cursor to end |
| ^W | Delete the previous word (trailing spaces trimmed, cut back to the last space) |
| Tab | Completion (below) |
| printable | Insert at cursor. If at end of line, echo the character; otherwise redraw |
| ESC sequences | ESC followed by a character other than `[` or `O` is dropped (Alt+key). `ESC O x` is normalized to `[x`. A sequence completes at the first character in `@`–`~` after at least 2 characters. Ignored while busy |
| `[A` / `[B` | History prev / next. Past the newest entry gives an empty line |
| `[C` / `[D` | Cursor right / left, emitting `\x1b[C` / `\x1b[D` |
| `[H`, `[1~` | Home |
| `[F`, `[4~` | End |
| `[3~` | Forward delete |

**Completion:**
- Ask the interpreter for `{start, options}` for `buf[0..pos]`.
- One option: insert it plus a trailing space (no space if it ends in `/`).
- Several options: if their longest common prefix extends the typed word, insert it. Otherwise print `\r\n` + the options joined by two spaces + `\r\n`, then redraw.

**Close:** marks the session closed, cancels the boot timer, interrupts the interpreter.

**File backend:** only if the interpreter has a VFS (Linux only). Uses `createSimBackend(vfs, username || 'admin')`.

### 4.2 Linux sim (`sim/linux.ts`)

**Identity:**
- user = `profile.username || 'admin'`
- host = `profile.name || profile.host || 'sim-host'`
- ip = `profile.host` if it is a dotted IPv4, else `10.20.0.99`
- role: `web` if host starts with "web", `db` if it starts with "db", else `generic`
- cwd starts at `/home/<user>`
- bootTime = now − (9 + h%30) days − (h%80000) seconds, where h is the FNV-1a 32-bit hash of the host:

```
h = 2166136261
for each UTF-16 code unit c: h = imul(h ^ c, 16777619)
h >>> 0
```

**Initial env:** `HOME, USER, HOSTNAME, SHELL=/bin/bash, PWD, PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin, LANG=en_US.UTF-8, TERM=xterm-256color`.
- `OLDPWD` is set by `cd`.
- `?` is set to `0` or `1` after each pipeline.

**Banner:**
- Bold yellow `SIMULATED SESSION: <host>`, then dim ` (no real network connection is made)`.
- Dim `Welcome to Ubuntu 24.04.1 LTS (GNU/Linux 6.8.0-45-generic x86_64)`.
- Dim `Type 'help' for the commands this simulator understands.`
- A blank line, then `Last login: <UTC string of now−5h, first 25 chars> from 10.20.0.50`.

**Prompt:** bold green `user@host`, then `:`, bold blue cwd (`~` or `~/…` under home), then `#` if user is root else `$`, then a space.

**Tokenizer:**
- Single and double quotes; inside double quotes `$VAR` expands. Backslash escapes the next character.
- Space and tab separate words.
- Operators: `|`, `&&`, `;`, `>`, `>>`.
- Unquoted `$VAR` or `$?` expands (unknown variables become empty).
- No globbing inside the tokenizer; globbing happens per argument later.

**Execution model:**
- The line splits on `;` and `&&`. A segment after `&&` is skipped if the previous one failed.
- An empty first segment while other tokens exist prints ``bash: syntax error near unexpected token `<op>'``.
- Each segment is a pipeline of stages split by `|`, plus at most one trailing redirect (the last one wins).
  - A redirect with no target word: ``bash: syntax error near unexpected token `newline'``.
  - An empty stage: ``bash: syntax error near unexpected token `|'``.
- `sudo X…` drops the `sudo` (any stage). A bare `sudo` gives "command not found".
- **Streaming path:** single stage, no redirect, and the command is `ping`, `traceroute`, `journalctl`, or `tail` with `-f`. These run asynchronously (below).
  - **BUG:** `ping` or `traceroute` in a pipeline or with a redirect gives "command not found", because they have no synchronous implementation.
- **Synchronous path:** each stage's output is the next stage's stdin.
  - Arguments not starting with `-` are glob-expanded: `*` and `?` match against one directory. Dotfiles match only if the pattern starts with `.`. Results are sorted. No match leaves the word unchanged. A path prefix is preserved.
  - A thrown error (`cmd: msg`) aborts the pipeline; the error becomes the output and `$?` is 1.
  - A redirect, if there was no failure, writes the output to the file (owner user, mode 0644, append for `>>`) and suppresses it. A VFS error prints `bash: <msg>`.
  - Non-empty output is printed with a trailing `\n` ensured.
- Flags: any argument matching `^-[A-Za-z]+$` is split into single-letter flags. Other arguments are "rest".
- Reading files:
  - Missing: `cmd: p: No such file or directory`.
  - Directory: `cmd: p: Is a directory`.
  - Data containing byte 0: `cmd: p: binary file (not shown)`.
- The shell's own `history` list records every line, including duplicates.

**Commands (complete list; tab completion offers COMMAND_NAMES):**

COMMAND_NAMES = cat cd clear cp date df du echo env exit free grep head help history hostname id ip journalctl ll ls mkdir mv ping ps pwd rm rmdir sort ss sudo systemctl tail top touch traceroute uname uniq uptime wc which whoami.

The following also work but are not in COMMAND_NAMES: `logout`, `netstat`, `vim/vi/nano/less/more`, `curl/wget/ssh/scp`.

- **help:** bold "Simulated Linux shell", then " — commands: " and all names, then "Pipes (|) into grep/head/tail/wc/sort, and > / >> redirects work. Tab completes. Ctrl+C stops ping/tail -f."
- **pwd:** prints cwd.
- **cd [dir|-|~…]:** no argument means `~`. `-` means OLDPWD. `~` prefix expands to HOME. Errors: `No such file or directory`, `Not a directory`. Sets OLDPWD and PWD. A first argument of `--` is treated as a path (§5 cd-here bug).
- **ls / ll:** `ll` is `ls -alF`. Supported flags: `l a d h` (F ignored). No paths means `.`.
  - Missing path: `ls: cannot access 'p': No such file or directory`.
  - Symlinks are followed unless `-l`.
  - Directory listing: `-a` adds `.` and `..`. Sorted by localeCompare, case-insensitive.
  - Multiple paths: each block is headed `p:` and blocks are separated by a blank line.
  - Long format starts with `total <ceil(n*4)>`. Each row: `mode nlink(pad 2) owner(padEnd 6) owner(padEnd 6) size(padStart to max width) "Mon DD HH:MM"` (or ` YYYY` if mtime is older than 180 days), then the coloured name, then ` -> target` for links.
    - nlink is 2 + number of subdirectories for a directory, else 1.
    - `-h` sizes: <1024 raw; else K/M/G, one decimal if < 10, otherwise rounded.
  - Short format: columns sorted down then across. Column width = longest name + 2; number of columns = floor(term cols / width).
  - Name colours: directory 1;34, link 1;36, `.tar|gz|tgz|zip|bz2|xz` 1;31, executable (any x bit) 1;32.
- **cat [files]:** with stdin and no files, passes stdin through. Otherwise concatenates the files.
- **echo:** joins its arguments with spaces and drops `-n` (the trailing newline is still added).
- **touch:** updates mtime, or creates an empty file owned by the user.
- **mkdir [-p]:** errors `cannot create directory 'p': No such file or directory | File exists`.
- **rm [-r|-R|-f], rmdir:**
  - `-f` ignores missing files.
  - rm on a directory without -r: `cannot remove 'p': Is a directory`.
  - A non-empty directory without -r: `Directory not empty`.
  - **BUG:** `rmdir` also deletes files.
- **mv / cp src… dest:** fewer than 2 arguments gives `missing file operand`. If dest is an existing directory, the target is `dest/basename`.
  - mv errors `File exists` when the target exists (real mv overwrites).
  - cp of a directory errors `-r not specified; omitting directory 'p'`. cp keeps the source mode; an existing target keeps its own mode and owner.
- **head / tail [-n N | -N] [file]:** default 10, from stdin or the last file. (`tail -f` streams; see below.)
- **wc [-l]:** `-l` prints only the line count. Otherwise prints lines, words and chars, each padStart 7, with no filename.
- **sort [-r]:** lexical; drops empty lines.
- **uniq:** collapses adjacent duplicates.
- **grep [-i -v -c -n] pattern [file]:** JS regex (`invalid regular expression` if it fails to compile). Only one file is supported. Matching runs on the ANSI-stripped line.
  - `-c` prints the count.
  - `-n` prefixes green numbers, but they count *filtered* lines, not source line numbers (**BUG**).
  - Matches are highlighted 1;31 unless `-v`.
  - Missing pattern: `usage: grep [-ivcn] pattern [file]`.
- **whoami** prints user. **hostname** prints host.
- **id:** `uid=1000(u) gid=1000(u) groups=1000(u),27(sudo),100(users)`.
- **uname [-a|-r]:**
  - `-a`: `Linux <host> 6.8.0-45-generic #45-Ubuntu SMP PREEMPT_DYNAMIC x86_64 x86_64 x86_64 GNU/Linux`
  - `-r`: `6.8.0-45-generic`
  - no flag: `Linux`
- **date:** `toUTCString()` with GMT replaced by UTC.
- **uptime:** ` HH:MM:SS up D days, H:MM,  2 users,  load average: L, L+.04, L+.09` where L = (h%40)/100.
- **df:** static 4 lines (tmpfs /run, /dev/sda2 78G /, /dev/sda1 /boot/efi), plus the db role's `/dev/sdb1 200G … /var/lib/postgresql` or otherwise `tmpfs 3.9G /dev/shm`.
- **free:** static (total 7936 MiB). `-h` is ignored.
- **ps:** with `-a`, `-e`, `-x` or the argument `aux`, lists all rows; otherwise only the user's rows.
  - Header: `USER PID %CPU %MEM VSZ RSS TTY STAT START TIME COMMAND`.
  - Rows: init 1, systemd-resolved 455, sshd 812, cron 910; web adds nginx 701/702; db adds postgres 941/977; user rows sshd 2201, -bash 2210, `ps aux` 2999.
  - VSZ = 12000 + pid×7; RSS = 3200 + pid×3; START "Oct12"; TIME `0:0<pid%9>`.
- **top:** a single static snapshot with header lines, a reverse-video column header, and 3 process rows (postgres or nginx, sshd, systemd). Not interactive.
- **ip [a|r…]:** a subcommand starting with `r` prints the route (`default via x.x.x.1 dev eth0 proto static` plus the /24 link route). Anything else prints `lo` and `eth0` with MAC `52:54:00:` + hex(h%0xffffff) split into byte pairs, and `inet ip/24 brd x.x.x.255`.
- **ss / netstat:** LISTEN rows for sshd:22, plus nginx 80/443 (web) or postgres 5432 (db), and one ESTAB row `ip:22 ↔ 10.20.0.50:51522`.
- **systemctl:**
  - Units: ssh, cron, systemd-resolved, plus nginx (web) or postgresql (db).
  - No verb or `list-units`: table of units.
  - `status unit[.service]`: green ●, Loaded, Active (running) since boot+60s, Main PID 600+hash(unit)%400, Tasks 3, Memory 8.2M, CGroup.
  - Unknown unit: `Unit X.service could not be found.` Missing unit: `systemctl: missing unit name`.
  - Other verbs (start/stop/…) print nothing.
- **history:** `%5d  line`.
- **env:** variables whose names start with an uppercase letter.
- **which x…:** `/usr/bin/x` for names in COMMAND_NAMES.
- **du [-h] [paths]:** fake. Prints `48K` (or `48` without -h) tab path; no paths gives `48K\t.`.
- **clear** clears the screen. **exit / logout** end the session.
- **vim, vi, nano, less, more:** `<cmd>: full-screen programs are not available in the simulator (use cat / echo >)`.
- **curl, wget, ssh, scp:** `<cmd>: networking tools are disabled in simulated sessions`.
- Anything else: `<cmd>: command not found` (`$?`=1).

**Streaming commands** (Ctrl+C runs the stop callback):
- **ping [-c N] target:**
  - Resolution: an IPv4 address as-is; `localhost` is 127.0.0.1; otherwise an `/etc/hosts` lookup in the VFS.
  - Errors: `ping: usage error: Destination address required`, `ping: X: Name or service not known`.
  - Header: `PING target (addr) 56(84) bytes of data.`
  - Replies every 1s: `64 bytes from <target (addr)|addr>: icmp_seq=n ttl=<64 local|57> time=t ms`. "Local" means addr starts with 10.20. or 127. Base rtt is 0.35ms for local, else 14 + hash(addr)%20; each reply is base × (0.9 + rand×0.25).
  - Ends after `-c` replies, or on ^C, with a summary: `--- target ping statistics ---`, `n packets transmitted, n received, 0% packet loss, time (n-1)*1000ms`, `rtt min/avg/max/mdev = …` where mdev = max − min.
- **traceroute target:** prints `traceroute to t (addr), 30 hops max, 60 byte packets`, then a hop every 450ms: `x.x.x.1`, `10.20.255.1`, `198.51.100.1`, `203.0.113.17`, addr. Each hop shows 3 times of n×2.1 + rand×1.5 ms. Unknown host: `traceroute: unknown host X`.
- **tail -f [file]** and **journalctl [...]**: file defaults to `/var/log/syslog`; journalctl always uses syslog and always follows. Prints the last 10 lines, then every 1.1s a line `<"Mon DD HH:MM:SS"> host <msg>`, cycling through 5 canned messages. Never ends on its own. A missing file prints `tail: cannot open 'f' for reading: No such file or directory`.

**Completion:**
- First word: COMMAND_NAMES by prefix.
- Otherwise: path completion relative to cwd, using the part up to the last `/`. Dotfiles appear only if the typed base starts with `.`. Directories (including links to directories) get a trailing `/`. Sorted.

### 4.3 VFS (`sim/vfs.ts`) and seeding

**Nodes:** `{type: dir|file|link, mode, owner, mtime, data?: bytes, children?: ordered map, target?}`.
- Path normalization: relative to cwd; handles `.`, `..`, and empty segments.
- `get(path, follow=true)` follows intermediate links and, if `follow`, the final link.
- Operations: `mkdir` (errors above), `mkdirp`, `write` (keeps an existing file's mode and owner, appends optionally, errors `Is a directory` / `No such file or directory`), `symlink`, `remove` (recursive flag), `rename` (errors `cannot stat…`, `cannot move to '…': No such directory | File exists`).
- Sizes: a directory reports 4096, a link the length of its target, a file the data length.
- `entry()` resolves links for type and size; mode comes from the link node itself.
- `list` sorts directories first, then by name.

**Seed** `seedLinuxFs(host, user, ip)`:
- **Top-level directories:** bin boot dev etc home opt proc root srv sys tmp usr var.
- **Subdirectories:** /etc/nginx/conf.d, /etc/ssh, /var/log/nginx, /var/www/html, /opt/app/releases, /usr/local/bin, and /home/u/backups and /home/u/.ssh owned by the user.
- **Files:**

| file | content |
|---|---|
| /etc/hostname | `host\n` |
| /etc/hosts | `127.0.0.1 localhost`, `ip host`, then web-01 10.20.0.11, db-01 10.20.0.21, core-sw-01 10.20.0.2, edge-rtr-01 10.20.0.1 (tab-separated) |
| /etc/os-release | Ubuntu 24.04.1 LTS (4 lines) |
| /etc/passwd | root, user (1000), www-data |
| /etc/ssh/sshd_config | "# SIMULATED FILE", Port 22, PermitRootLogin no, PasswordAuthentication no, PubkeyAuthentication yes, UsePAM yes, X11Forwarding no, ClientAliveInterval 60 |
| /etc/nginx/nginx.conf | short static config |
| /var/www/html/index.html | contains the host name |
| /var/log/syslog | 60 lines, timestamps now − (60−i)×97s, formatted `"Mon DD, HH:MM:SS"` (toLocaleString en-US), then `host <msg>`, cycling through 8 messages: sshd accepted publickey, systemd session, CRON, UFW BLOCK from 203.0.113.9, failed password from 198.51.100.23, postgres checkpoint (db) or nginx worker exit, systemd-resolved DNS, SYN flooding |
| /var/log/auth.log | the sshd lines of syslog |
| /var/log/nginx/access.log | 40 lines, clients 10.20.0.50–58, paths `/`, `/api/health`, `/static/app.js`, `/login`, statuses cycling 200,200,304,404,500 |
| /var/log/nginx/error.log | 1 line (favicon) |
| ~/notes.txt | runbook text |
| ~/deploy.sh | 0755 |
| ~/.bashrc | |
| ~/.ssh/authorized_keys | 0600 |
| ~/backups/host-2026-10-12.tar.gz | 48,213 bytes of 0x07 |
| ~/backups/host-2026-10-06.tar.gz | 47,090 bytes of 0x07 |
| /opt/app/releases/v1.4.2.txt | |
| /opt/app/current | symlink to /opt/app/releases, owned by user |
| /usr/local/bin/rotate-logs | 0755 |

- **BUG:** the backups contain no NUL byte, so `cat` prints about 48k BEL characters.
- **mtime "aging":** recursively, `mtime = now − (i%40) days − ((i×3,700,000) % day)`, starting with i=3 at the root; each child gets i+1+child.mode.

### 4.4 Cisco IOS sim (`sim/cisco.ts`)

No VFS, so no file view.

**Identity:**
- host = `profile.name || 'Router'` with whitespace replaced by `-`
- isSwitch = host matches `/sw/i`
- ip = profile.host if IPv4, else 10.20.0.2
- boot = now − (3..42 random) days

**Interfaces** `{name, ip|null, mask (default 255.255.255.0), shut, cable, desc}`:
- **Switch:** Gi1/0/1 "to web-01"; Gi1/0/2 "to db-01"; Gi1/0/3 (no cable); Gi1/0/4 "spare" (shut); Gi1/0/24 "uplink to edge-rtr-01"; Vlan1 ip.
- **Router:** Gi0/0 ip "LAN"; Gi0/1 203.0.113.2/255.255.255.252 "WAN uplink"; Gi0/2 (no cable, shut); Loopback0 10.255.0.1/32 "router-id".
- **Status:** shut gives `administratively down`/`down`; no cable gives `down`/`down`; otherwise `up`/`up`.

**Banner:** bold yellow `SIMULATED SESSION: host`, dim ` (no real device is contacted)`, then `\nUser Access Verification\n\n`. There is no login prompt.

**Prompt:** `host>` (user), `host#` (priv), `host(config)#`, `host(config-if)#`.

**Parsing:**
- Split on whitespace. `is(i, full)` means words[i] is non-empty and is a prefix of `full` (case-insensitive on the input).
- Invalid input prints spaces (as many as the prompt is long) + `^\n% Invalid input detected at '^' marker.` The caret is always at column 0 of the command, never at the actual error.

**Command order:**
1. `?`: `Exec commands:\n  configure  enable  exit  ping  show  terminal  write`.
2. `end` (≥3 chars) in config or config-if: go to priv.
3. `exit` / `logout` prefixes:
   - config-if goes to config; config goes to priv; user or priv ends the session.
   - **BUG:** single letters like `e` or `l` match and log the user out.
4. **config-if** (optional `no` prefix):
   - `shutdown` (prefix, ≥2 chars): `shut = !no`.
   - `description <text>` (exact word): sets the description; `no description` clears it.
   - `ip address A M` (`address` may be a prefix): sets ip and mask. Non-IPv4 values give `% Incomplete command.` `no ip address` sets ip to null.
   - Anything else is invalid.
5. **config:**
   - `hostname X`: sets host.
   - `interface <name>`: the rest of the words are joined. Matching splits the alpha prefix from the numeric suffix: the alpha prefix of the real name must start with the typed alpha prefix, and the suffix must be equal (so `gi1/0/1`, `vlan1`, `lo0` all work). Enters config-if. Not found: spaces(prompt length + 10) + `^\n% Invalid input…`.
   - `ip …`, `no …`, `enable…`, `username…`: accepted as silent no-ops.
   - Anything else (including `show`) is invalid.
6. **user/priv:**
   - `enable` (≥2 chars): go to priv.
   - `disable` (≥4): go to user.
   - `configure` (≥4): in user mode, `% Invalid input detected at '^' marker.`; otherwise go to config and print `Enter configuration commands, one per line.  End with CNTL/Z.`
   - `terminal …`: no-op.
   - `write…`, or `copy` with a second word matching `/run/i`: `Building configuration...\n[OK]`.
   - `ping X` (≥2 chars).
   - `show …` (≥2 chars).
   - Anything else is invalid.

Ctrl+Z is ignored.

**show subcommands** (prefix matching):
- `version`: IOS 15.7(3)M4 text. Model C3750E / WS-C3750X-24T-S for a switch, C2900 / CISCO2911/K9 for a router. Uptime in weeks/days/hours/minutes; image file; memory; `Processor board ID FTX<1000+hash%8999>ABCD`; `<n> Gigabit Ethernet interfaces`; config register 0x2102.
- `clock`: `*HH:MM:SS.000 UTC <Date.toDateString>`.
- `ip interface brief`: header `Interface              IP-Address      OK? Method Status                Protocol`. Rows: name padEnd 23, ip or `unassigned` padEnd 16, `YES `, `manual`/`unset` padEnd 7, status padEnd 22, protocol.
- `ip route`: Codes line; gateway of last resort 203.0.113.1; `S* 0.0.0.0/0 [1/0] via 203.0.113.1`; C and L lines for the first non-shut interface with an ip that is not Loopback0.
- `running-config` / `run`: denied in user mode. Otherwise "Building configuration...", "Current configuration : 1534 bytes", version 15.7, service lines, hostname, each interface block (description / ip address or `no ip address` / shutdown / `!`), `ip route 0.0.0.0 0.0.0.0 203.0.113.1`, `line vty 0 4` with `login local` and `transport input ssh`, `end`.
- `vlan` (switch only): VLAN 1 default with all Gi ports abbreviated `Gi…`, 10 servers, 99 mgmt.
- `cdp neighbors`: one row. Switch: `edge-rtr-01 Gig 1/0/24 … R CISCO2911 Gig 0/0`. Router: `core-sw-01 Gig 0/0 … S I WS-C3750X Gig 1/0/24`.
- `interfaces status` (switch only): Port / Name (18 chars) / Status (`disabled`, `notconnect` or `connected`) / Vlan 1 / Duplex (`a-full` or `auto`) / Speed (`a-1000` or `auto`) / Type `10/100/1000BaseTX`.
- Anything else is invalid.

**ping X:**
- No target: `% Incomplete command.`
- Otherwise prints `\nType escape sequence to abort.\nSending 5, 100-byte ICMP Echos to X, timeout is 2 seconds:`, then 5 characters every 250ms: `!` if X matches `^10\.20\.|^10\.255\.|^203\.0\.113\.`, else `.`. Then `Success rate is 100 percent (5/5), round-trip min/avg/max = 1/2/4 ms` or `0 percent (0/5)`.
- Hostnames are not resolved. ^C stops it.

**Completion:** first word only, prefix match over a per-mode list:
- exec: clear configure copy disable enable exit ping show terminal write (`clear` is not implemented and gives invalid)
- config: end exit hostname interface ip no
- config-if: description end exit ip no shutdown

### 4.5 Sim file backend (`sim/simFs.ts`)

- info: `{label:'SIM', simulated:true, sep:'/', home:'/home/<user>'}`.
- `stat` does not follow the final link.
- `mkdir` is owned by the user. `remove` is recursive.
- `download` writes the node's data to a real local file and reports a single progress event. A node with no data gives `<path>: not a file`.
- `upload` reads the local file, rejects anything over 64 MiB (`simulated filesystems are limited to 64 MB per file`), and writes it owned by the user.
- **Persistence:** none. The VFS is rebuilt on every connect, so reconnecting resets it.

---

## 5. File backends and transfers

**FileBackend interface:** `info`, `list(path)`, `stat(path) -> entry|null`, `mkdir`, `rename(from,to)`, `remove(path)` (recursive), `download(remote, local, progress(done,total))`, `upload(local, remote, progress)`.
- Paths are absolute and use `info.sep`.
- `modeString(mode&0o777, isDir, isLink)`: first character `l`, `d` or `-`, then rwx×3.
- Backend `list` sorts directories first, then by name with localeCompare.

**SFTP:**
- `home` = `realpath('.')`, falling back to `/`.
- `list` = `readdir`, skipping `.` and `..`. Symlinks are resolved with `stat` to get the target's type, size and mtime.
- `owner` = 3rd whitespace field of `longname`, falling back to the uid.
- `remove` is recursive: stat, then unlink or rmdir after removing children.
- Transfers use `fastGet`/`fastPut` with step progress.

**Local:**
- `sep` is `\` on Windows, `/` elsewhere; `home` is the home directory.
- `lstat`; links are followed for type, size and mtime; owner is the numeric uid as a string.
- `remove` = `rm -r` without force.
- Copy uses streams with per-chunk progress, then a final (total, total).

**Explorer IPC semantics** (`main/index.ts`):
- `fs:info` returns null when the session has no backend.
- Other calls throw "This session has no file view." in that case.
- `remove` processes paths sequentially.

**Transfers engine** (`main/transfers.ts`):

*Download(paths):*
- Exactly one path that is a file: native **Save** dialog with the default name = basename. The OS handles any overwrite prompt. Then run the job.
- Anything else (several paths, or a folder): **choose-folder** dialog ("Download to folder", with create-folder allowed).
  - Collect the top-level basenames that already exist locally.
  - If any exist, show one warning dialog with buttons [Replace, Cancel], default Cancel. Message: `"<name>" already exists at the destination.` or `N items already exist at the destination.` Detail: up to 8 names, or `Replacing it overwrites its contents.` when there is one.
  - Cancel aborts everything.
- One job per top-level path.

*Upload(remoteDir, localPaths?):*
- With no paths given, an open dialog (`Upload to <dir>`, files + directories + multi-select).
  - On Windows/Linux, Electron cannot combine the file and directory pickers, so only one kind is offered. Behavior is platform-dependent (**HALF**).
- For each name already existing remotely (`backend.stat`), the same overwrite confirmation, once.
- One job per top-level path.

*Job plan:* recursive. A directory gives a `dir` job, then children; a file gives a `file` job with its size.
- Download directories: `mkdir -p` locally.
- Upload directories: `backend.mkdir`; an error is ignored if the directory already exists (merge).
- Planning errors (for example a missing path) reject the IPC call, and the explorer shows the error.

*Run:*
- Jobs run fire-and-forget, so several top-level items transfer concurrently. Files within one job run sequentially.
- Events on `fs:transfer`:
  1. `{id: uuid, sessionId, name: basename, direction, transferred, total: sum of file sizes, state}`
  2. `active` with 0 first, then progress events throttled to one per 100ms (`base + done`, cumulative across files)
  3. finally `done` (transferred = total), or `error` with transferred = the base at failure and the `error` message
- No cancel (**HALF**). No resume.

**Export text** (`files:saveText`): save dialog with filters `Text / Config [txt,cfg,conf,log]`, `JSON [json]`, `All Files`. Writes UTF-8. Returns false if cancelled.

---

## 6. AI (`main/ai.ts`, `shared/obfuscate.ts`)

All requests are made in the main process. Terminal context is obfuscated there, immediately before sending.

**Entry points:**
- **sendChat(settings, messages, terminalContext):**
  - system = the chat system prompt below + "\n\n" + `obfuscate(context)`
  - `max_tokens` 1024
  - `messages` = the UI history (user/assistant pairs, error bubbles excluded)
  - context = the active pane's *entire* scrollback (up to 10,000 lines)
- **analyzeDevice(settings, context):**
  - system = ANALYSIS_INSTRUCTIONS (below)
  - one user message: `Terminal output to analyze:\n\n<obfuscated>`
  - `max_tokens` 2048
  - No truncation for either call (**BUG**: large buffers can exceed context limits).

**Chat system prompt** (verbatim, concatenated):
> You are a helpful, ethical network engineering assistant embedded in a terminal app. Infer the device vendor and OS from the terminal context below when you can (Cisco IOS/IOS-XE/NX-OS, Juniper JunOS, Huawei VRP, Arista EOS, MikroTik RouterOS, Fortinet, HP/Aruba, etc). When the user asks how to do something or what to run, answer with the exact CLI command(s) for that vendor in a fenced code block plus a short explanation — the UI lets them send it straight to the terminal's prompt with one click, so give a real, runnable command rather than a vague description. If the vendor is unclear or you're not confident in the syntax, say so instead of guessing. Never invent command output you have not actually been shown. The following is sanitized terminal output for context (secrets and public IPs are already redacted):\n\n<context>

**ANALYSIS_INSTRUCTIONS:**
- Opening: you are an assistant that extracts structured facts from raw device output (show version/interfaces/ip int brief/cdp/lldp across Cisco/Juniper/Huawei/Arista/MikroTik/HP/Fortinet).
- Respond with ONLY a single raw JSON object of exactly this shape: `{"vendor","model","osVersion","hostname","interfaces":[{"name","status":"up|down|admin-down|unknown","ipAddress":string|null,"description":string|null}],"neighbors":[{"localPort","remoteDevice","remotePort"}],"notes":[]}`.
- Rules: only facts present in the text; use "unknown", "" or [] when absent; notes are short observations (interfaces down, error counters, EOL software); pass redaction placeholders through unchanged.

**Parsing the analysis reply:**
- Take the first fenced block (```` ```json ```` or plain ```` ``` ````) if present, otherwise the whole text.
- Slice from the first `{` to the last `}`, then `JSON.parse`. Failure gives "The AI response was not valid JSON. Try again."
- Coerce fields:
  - Strings default to `'unknown'`; ports default to `''`.
  - Status not in {up, down, admin-down} becomes unknown.
  - ipAddress and description: falsy becomes null.
  - notes are mapped to strings.

**Providers:**

| provider | endpoint | headers | body | reply path | default model |
|---|---|---|---|---|---|
| openai | POST `https://api.openai.com/v1/chat/completions` | `Authorization: Bearer <key>` | `{model, messages:[system,...], max_tokens}` | `choices[0].message.content` | gpt-4o-mini |
| local | POST `<baseUrl without trailing slashes>/chat/completions`, baseUrl default `http://localhost:11434/v1` | Bearer only if key is non-empty | `{model: settings.model, messages, max_tokens}` | same as openai | none (required in UI) |
| anthropic | POST `https://api.anthropic.com/v1/messages` | `x-api-key`, `anthropic-version: 2023-06-01` | `{model, max_tokens, system, messages}` | `content[0].text` | claude-sonnet-5 |
| gemini | POST `https://generativelanguage.googleapis.com/v1beta/models/<model>:generateContent?key=<key>` (key in the URL) | | `{systemInstruction:{parts:[{text}]}, contents:[{role: 'model' for assistant else 'user', parts:[{text}]}], generationConfig:{maxOutputTokens}}` | `candidates[0].content.parts[].text` joined | gemini-2.5-flash |

All bodies are JSON with `Content-Type: application/json`. An empty `settings.model` falls back to the default model.

**Error mapping:**
- Labels: OpenAI / Anthropic / Gemini / "the local endpoint".
- Network failure:
  - local: `Couldn't reach the local server at <baseUrl>. Make sure it's running and the base URL is correct.`
  - others: `Couldn't reach <label>. Check your internet connection.`
- HTTP failure. `apiMessage` = `body.error.message ?? body.message`. Rules apply in order:
  1. 401, 403, or apiMessage matching `/api key/i`:
     - local: `The local server rejected the request (<status>). It may require an API key/token — check its settings.`
     - others: `Invalid API key for <label>. Check the key in AI settings.`
  2. 404, or apiMessage matching `/model/i`: `Model "<model>" wasn't found on <label>. Check the model name in AI settings.` (**BUG**: any message that mentions "model" gets mislabelled.)
  3. 429: `<label> rate limit reached. Wait a moment and try again.`
  4. ≥500: `<label> is having issues right now. Try again shortly.`
  5. Otherwise: `<label> error (<status>): <apiMessage ?? raw body>`.

**Obfuscation** (`obfuscateTerminalBuffer`). Steps apply in this order:

1. **maskKeys:**
   - PEM blocks `/-----BEGIN [^-]+-----[\s\S]*?-----END [^-]+-----/g` become `[REDACTED_CRYPTO_KEY]`.
   - Long tokens `/\b[A-Za-z0-9+/=_-]{32,}\b/g` become `[REDACTED_TOKEN]`. Because `/` is in the class, long file paths are also redacted.
2. **maskPasswords**, applied sequentially. Replacement is `"<group1> [REDACTED_PASSWORD]"`, or `"password [REDACTED_PASSWORD]"` when there is no capture group (JS passes the match offset as a number):
   - `/\b(pass(?:word)?|pwd|secret)\s*[:=]?\s+\S+/gi`
   - `/\b(enable\s+(?:secret|password))\s+\S+\s+\S+/gi`
   - `/\b(enable\s+(?:secret|password))\s+\S+/gi`
   - `/-p\s+\S+/g`
   - The `:` or `=` separator is dropped from the output.
3. **maskIpv4:** `/\b(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})\b/g`. Any octet > 255 leaves the match unchanged. RFC1918 addresses (10/8, 172.16–31, 192.168) are kept. Everything else, including 127.x, 100.64/10 and 0.0.0.0, becomes `[REDACTED_IP]`.

Obfuscation **BUGs**:
- **Hash leaks** (pattern 1 runs first and consumes the type digit):
  - `enable secret 5 $1$salt$hash` becomes `secret [REDACTED_PASSWORD] $1$salt$hash`, so the hash survives.
  - `username x password 7 0822455D0A16` leaks the type-7 string the same way.
  - Patterns 2 and 3 are effectively dead.
- **No-space key=value:** `password=foo` is *not* matched because `\s+` is required after the separator, despite the code comment.
- **False positives:** `-p` hits `ssh -p 2222`, `mkdir -p x`, etc.
- **Not covered:** IPv6, hostnames, usernames, SNMP communities.

**Settings UI behavior:** see §9 (AIChatPanel).

---

## 7. Device parsers and Quick scan (`shared/deviceParsers.ts`)

`quickParseDevice(buffer)` runs on the active pane's full buffer. It returns null when nothing is recognized.

**Vendor:** first match in this order:

| vendor | regex |
|---|---|
| Cisco | `/Cisco (IOS\|IOS-XE\|IOS XE\|NX-OS)\b/i` |
| Juniper | `/JUNOS\|Juniper Networks/i` |
| Huawei | `/Huawei Versatile Routing Platform\|\bVRP\s*\(R\)/i` |
| Arista | `/Arista Networks EOS/i` |
| MikroTik | `/RouterOS/i` |
| Fortinet | `/FortiOS/i` |

**Hostname:** `/\n([A-Za-z0-9._-]{1,32})[>#]\s*$/`, the last prompt line of the buffer. `host(config)#` and Linux `$` prompts do not match.

**Interface tables:**
- If `/Interface\s+IP-Address\s+OK\?/i` is present: Cisco `show ip interface brief` rows matched with `/^(\S+)\s+(\d{1,3}(?:\.\d{1,3}){3}|unassigned)\s+\S+\s+\S+\s+(up|down|administratively down)\s+(up|down)\s*$/gim`.
  - Status comes from the Status column: `admin…` gives admin-down; `up` gives up; `down` gives down.
  - ip: `unassigned` becomes null. description: null.
- Else if `/Admin\s+Link\s+Proto/i` is present: Juniper `show interfaces terse` rows matched with `/^(\S+)\s+(up|down)\s+(up|down)(?:\s+inet\s+(IPv4)\/\d+)?/gim`.
  - admin down gives admin-down; otherwise the link status.
  - The IP is captured only when it is on the same line.

**Result:**
- matched = vendor, hostname, or at least one interface found.
- Output `{vendor ?? 'unknown', model:'unknown', osVersion:'unknown', hostname ?? 'unknown', interfaces, neighbors:[], notes, matched:true}`.
- When no interfaces were found, notes contain: `Recognized a device prompt but no supported interface table (Cisco "show ip interface brief" / Juniper "show interfaces terse"). Try Analyze for AI-based parsing.`

**Quick scan command (`term.scan`):** opens the analysis dialog with source `local`. On null, the dialog shows the error `No recognized command output in this session (Cisco "show ip interface brief" / Juniper "show interfaces terse" supported). Try Analyze for AI-based parsing instead.`

**Analyze command (`term.analyze`):**
- Opens the dialog with source `ai` and loads AI settings.
- No settings: error `No AI provider configured yet. Open the AI panel and add your API key first.`
- Otherwise: loading state, then the result or the error message.

---

## 8. Commands and shortcuts

Every menu item sends its command id to a single `runCommand(id)`. The native menu uses the `mac` accelerator on macOS and `other` elsewhere. The palette shows the same hints.

| id | label | macOS | Win/Linux | action |
|---|---|---|---|---|
| session.new | New session… | Cmd+N | Ctrl+Shift+N | open SessionDialog (create) |
| session.local | New local terminal | Cmd+T | Ctrl+Shift+T | new tab with localProfile |
| session.quick | Quick connect… | Cmd+L | Ctrl+Shift+L | focus the toolbar quick-connect input |
| session.reconnect | Reconnect session | Cmd+Shift+R | Ctrl+Shift+R | reconnect the active pane |
| session.duplicate | Duplicate session in new tab | none | none | new tab with the active pane's profile |
| palette.open | Go to session / command… | Cmd+P | Ctrl+Shift+P | open the palette (not listed inside the palette) |
| tab.close | Close tab | Cmd+Shift+W | Ctrl+Shift+Q | |
| tab.next | Next tab | Ctrl+Tab | Ctrl+Tab | wraps around |
| tab.prev | Previous tab | Ctrl+Shift+Tab | Ctrl+Shift+Tab | wraps around |
| tab.moveLeft | Move tab left | Cmd+Shift+[ | Ctrl+Shift+PageUp | no-op at the edge |
| tab.moveRight | Move tab right | Cmd+Shift+] | Ctrl+Shift+PageDown | |
| pane.splitRight | Split right | Cmd+D | Ctrl+Shift+D | split the active pane (`row`) with the same profile (localProfile if none) |
| pane.splitDown | Split down | Cmd+Shift+D | Ctrl+Shift+E | `col` |
| pane.close | Close pane | Cmd+W | Ctrl+Shift+W | closing the last pane closes the tab |
| pane.focusLeft/Right/Up/Down | Focus pane … | Cmd+Alt+Arrow | Ctrl+Alt+Arrow | geometric neighbour |
| pane.zoom | Maximize / restore pane | Cmd+Shift+Enter | Ctrl+Shift+Enter | only with ≥2 panes |
| view.sidebar | Toggle sessions sidebar | Cmd+B | **Ctrl+B** | steals Ctrl+B from the shell (tmux prefix, readline), contradicting the design comment (**BUG**) |
| view.explorer | Toggle file explorer | Cmd+E | Ctrl+Shift+B | toggles `tab.explorer` |
| view.ai | Toggle AI panel | Cmd+I | Ctrl+Shift+I | |
| view.theme | Toggle light / dark theme | none | none | **BUG**: reads the `data-theme` attribute, which is absent under `system`, so it always assumes dark and sets light; under OS light theme the first toggle does nothing visible |
| term.find | Find in terminal | Cmd+F | Ctrl+Shift+F | toggles the global `ui.find` |
| term.clear | Clear terminal | Cmd+K | Ctrl+Shift+K | clears the local emulator only |
| term.fontUp/Down | Increase/Decrease font size | Cmd+= / Cmd+- | Ctrl+= / Ctrl+- | global, clamped 8–28 |
| term.fontReset | Reset font size | Cmd+0 | Ctrl+0 | 13 |
| term.export | Export terminal output… | none | none | save `<name lowercased, whitespace→->.txt` with the full buffer |
| term.scan | Quick scan device output | none | none | §7 |
| term.analyze | Analyze device with AI | none | none | §7 |
| edit.selectAll | (macOS Edit menu "Select All", Cmd+A) | Cmd+A | none | select all in a focused native input, else select all in the terminal |

**Menu bar order:** [app menu (mac)], Session, [Edit (mac): undo, redo, separator, cut, copy, paste, Select All], Tab, Pane, Terminal, View, Window, [Dev: reload, toggle devtools (dev builds)]. Each group lists COMMANDS filtered by `group`, in table order.

**Non-menu keys:**
- Cmd+1…9 (mac) / Alt+1…9 (others): jump to tab N; 9 = last tab. Requires no Shift or other modifiers. Handled in the window's capture phase.
- **Terminal:**
  - Enter on a closed or error pane reconnects (the key is consumed).
  - Win/Linux: Ctrl+C with a selection, or Ctrl+Shift+C, copies the selection (no ^C sent). Ctrl+V and Ctrl+Shift+V are left to the native paste.
  - macOS: copy and paste go through the Edit menu. The hidden textarea is kept in sync with the selection.
  - `macOptionIsMeta: true`.
- **Dev builds:** the electron-toolkit optimizer adds F12 for devtools; in production it blocks Ctrl/Cmd+R reload.

---

## 9. UI

### 9.1 Theme, fonts, global styles

**Fonts:**
- UI: IBM Plex Sans 400/500/600 (fallback system-ui).
- Mono and terminal: JetBrains Mono 400/500/700 (fallbacks Menlo, Consolas, SFMono-Regular).
- Type scale: 2xs 10/14, xs 11/16, sm 12/16 (the body default), base 13/18 px.
- Radius 2–4px. Flat design, 1px borders, no gradients or glows. Amber is reserved for "SIMULATED".

**Colour tokens:** `:root` is dark. Light applies under OS light preference (when `data-theme` is not `dark`) or `data-theme=light`.

| token | dark | light |
|---|---|---|
| background | hsl(220 7% 9%) #151619 | hsl(210 14% 95%) #f0f2f4 |
| foreground | hsl(215 12% 86%) #d7dbe0 | hsl(215 20% 14%) #1d232b |
| chrome (toolbar, tabbar, status) | hsl(220 7% 13%) #1f2023 | hsl(210 14% 90%) #e2e6e9 |
| sidebar | hsl(220 7% 11%) #1a1b1e | hsl(210 14% 92%) #e8ebed |
| card (dialogs, menus) | hsl(220 7% 14%) #212326 | #ffffff |
| card-foreground | = foreground | = foreground |
| border | hsl(220 6% 21%) #323439 | hsl(210 10% 80%) #c7ccd1 |
| muted | hsl(220 7% 17%) #282a2e | hsl(210 12% 88%) #dde0e4 |
| muted-foreground | hsl(215 7% 60%) #9298a0 | hsl(215 8% 40%) #5e656e |
| accent (hover) | hsl(220 7% 18%) #2b2d31 | hsl(210 12% 86%) #d7dbe0 |
| primary | hsl(212 62% 56%) #498ad4 | hsl(212 70% 42%) #2066b6 |
| primary-foreground | #fff | #fff |
| success | hsl(142 32% 50%) #57a875 | hsl(142 40% 32%) #317249 |
| warning (SIM) | hsl(38 62% 54%) #d29d41 | hsl(34 75% 34%) #985f16 |
| destructive | hsl(4 58% 58%) #d25e56 | hsl(4 60% 45%) #b8372e |

**Common alpha uses:**
- selection rows: primary/20–25%
- hover: accent/60%
- SIM badge: border warning/50%
- text selection: primary/32%
- focus ring: 1px inset primary
- scrollbars: 10px, thumb = border colour, hover = muted-foreground/60%

**Theme setting:** `ui.theme` ∈ system | light | dark, default system.
- The toolbar computes "dark" from the setting plus the OS preference (it does not react live to OS changes) and toggles to the explicit opposite.

**Terminal surface:** always near-black `#0b0c0d`, in both themes. xterm.js settings:
- cursorBlink, block cursor, outline cursor when inactive
- lineHeight 1.2, scrollback 10000
- `drawBoldTextInBrightColors: false`
- padding left 8px, top 4px

| colour | hex |
|---|---|
| background / cursorAccent | #0b0c0d |
| foreground / cursor / white | #d3d7dc |
| selection | #2f5f9a88 |
| black | #1b1d20 |
| red | #e5766d |
| green | #7fbf7a |
| yellow | #d6b35a |
| blue | #5c9de0 |
| magenta | #b58be0 |
| cyan | #5fb3c9 |
| brightBlack | #5d646c |
| brightRed | #f0928a |
| brightGreen | #9fd69b |
| brightYellow | #e6c97a |
| brightBlue | #82b6ec |
| brightMagenta | #c9a8ec |
| brightCyan | #86cbdb |
| brightWhite | #f2f4f6 |

- Find colours: match bg #5a4a1a, active match bg #9a7a1c, ruler colours #d6b35a / #e6c97a.
- URLs in output are clickable (web-links addon) and open externally.

**Output highlighter** (`lib/highlight.ts`): an overlay that never modifies the byte stream.

*When it runs:*
- After each parsed write (coalesced to one per animation frame).
- Scans lines from just after the last scanned line, never more than 600 lines above the cursor, up to but excluding the cursor line ("finished lines" only).
- Skipped on the alternate screen (vim, top, less).
- Skips lines longer than 400 characters.
- For each rule match, it colours the cells only if the match's first cell has the default foreground, so real ANSI colours win. Decorations are anchored to markers and scroll with the content.
- Disabling it removes all decorations; enabling it clears them and rescans.

*Rules* (applied in order; overlaps simply stack):

| category | colour | regex |
|---|---|---|
| IPv4 (+/prefix, +:port) | #5fb3c9 | `\b\d{1,3}(?:\.\d{1,3}){3}(?:\/\d{1,2})?(?::\d{1,5})?\b` |
| MAC | #5fb3c9 | `\b[0-9a-f]{2}(?::[0-9a-f]{2}){5}\b` (i) |
| error | #e5766d | `\b(?:error\|failed\|failure\|denied\|refused\|fatal\|critical\|panic\|unreachable\|timed out\|timeout\|down\|invalid\|not found)\b` (i) |
| warn | #d6a444 | `\b(?:warn(?:ing)?\|deprecated\|blocked)\b` (i) |
| ok | #6fbf8a | `\b(?:OK\|success(?:ful(?:ly)?)?\|running\|connected\|established\|listening\|LISTEN\|active\|enabled\|accepted\|up(?=\s+(?:up\|down)\b\|\s*$))\b` (case-sensitive) |
| time | #8a94a0 | `\b\d{2}:\d{2}:\d{2}(?:\.\d+)?\b` |

`ui.highlight` defaults to on and is toggled with the toolbar Highlighter button.

### 9.2 App layout (top to bottom)

- **Toolbar:** 36px.
- **Middle row:**
  - Sidebar (if shown): width `sidebarW`, default 248, clamped 180–520. Followed by a 5px drag splitter that turns primary/40% on hover. Opening the sidebar focuses its search box.
  - Main column: TabBar (32px), then the Workspace.
  - AIChatPanel (384px wide, right edge) when open.
- **StatusBar:** 24px.
- **Overlays:** DeviceAnalysis dialog, SessionDialog, CommandPalette, context menu, confirm/prompt dialogs.

### 9.3 Toolbar

Background chrome, bottom border, window drag area (buttons and inputs are not draggable). Contents, left to right:

1. Logo (16px) and bold mono "facterm".
2. **[+ Session]** opens the SessionDialog in create mode.
3. **[Local]** opens a new local terminal.
4. Separator.
5. **Split right** / **Split down**: disabled without an active pane.
6. **Maximize**: disabled with fewer than 2 panes; highlighted when zoomed.
7. Separator.
8. **File explorer**:
   - Disabled when there is no pane or the pane is a Cisco sim.
   - Active when `tab.explorer` is set and the pane is capable.
   - Clicking toggles `tab.explorer`.
9. **Find**: disabled without a pane; active when `ui.find`.
10. **Highlighter** toggle: active when `ui.highlight`.
11. **Quick-connect** (centred, max 448px, id `quick-connect`):
    - Zap icon; placeholder `Quick connect:  user@host[:port]   (SSH)`.
    - Enter parses the text. Invalid input gives a red border, cleared on the next edit. Valid input clears the box and opens a new SSH tab.
    - Escape blurs and clears.
12. **AI** toggle (active when the panel is open).
13. **Theme** button: shows a Sun icon in dark mode, Moon in light; the tooltip says which theme it switches to.
14. **Command palette** button.

Toolbar buttons are 24px tall with a small icon. Active state: primary/25% background. Disabled: 35% opacity.

### 9.4 Sidebar (sessions)

**Header (32px):** "SESSIONS" (2xs, uppercase, muted), then a [New folder] icon (prompt dialog) and a [New session] icon.

**Search box** (id `session-search`, placeholder "Filter sessions", ✕ clear button):
- Match rule: every whitespace-separated word must be a substring of `"name host username folder type"` lowercased. Sim profiles contribute "sim simulated" for the type.
- Esc clears.
- ArrowDown or Enter moves focus to the list and selects the first row. Enter also opens the session when exactly one session row is visible.

**Tree:**
- Folders are sorted by name. Sessions are sorted by name (numeric-aware).
- Indent 8 + depth×14px; session rows get an extra 12px. Row height 22px.
- While filtering, folders with no matching sessions are hidden and every folder is expanded.
- Expanded state persists in localStorage. On first run every folder is expanded.

**Folder row:** chevron, open/closed folder icon, name, recursive session count on the right (mono 2xs).
- Click selects and toggles.
- Context menu: New session here… (draft folder preset), New subfolder…, Rename… (prompt prefilled), separator, Delete folder… (danger; confirms "Sessions inside are kept and moved up one level.").
- Accepts dropped sessions: moves the session in and expands the folder. The drop target gets a primary/25% background and an outline.

**Session row:**
- Colour tag: 3px bar at x=3 with 4px vertical inset.
- Active marker: 2px primary bar at the left when this profile is the active pane's profile and it is connected or connecting. The row gets a primary/20% background when active or selected.
- Status dot (6px): green connected, amber connecting, red error, hollow ring otherwise. It shows the best status across all panes using the profile (connected > connecting > error > closed/idle).
- Type icon: Server for SSH, SquareTerminal for local, FlaskConical in amber for sim.
- Name, then on the right either a `SIM` badge (amber border, mono 2xs) or the host (`local` for local profiles).
- Tooltip: name plus either "SIMULATED device (no network)", "Local shell", or `user@host:port`.
- Click selects. Double-click opens a new tab.
- Draggable with drag type `application/x-facterm-session` carrying the profile id.
- Context menu: Connect, Open in split right, Open in split down, separator, Edit…, Duplicate (new uuid, name + " copy", saved immediately), separator, Delete… (danger; confirms "The saved session is removed. Open tabs stay open.").

**List background:**
- Dropping a session moves it to the top level (shows a dashed "Move to top level" hint).
- Context menu: New session…, New folder….
- Empty-state text: "No sessions match." when filtering, else "No saved sessions yet. Use + to add an SSH host, a local shell, or a simulated device."

**List keyboard:**

| key | action |
|---|---|
| ↓ / ↑ | move selection |
| Home / End | first / last row |
| → | expand a collapsed folder, else move down |
| ← | collapse an expanded folder, else jump to the parent folder row |
| Enter | open the session in a new tab (Alt/Shift: split right) or toggle the folder |
| F2 | edit the session |
| Delete / Backspace | confirm, then delete the session |
| / | focus search |

**Footer (24px, mono 2xs):** "`N` saved" and "`M` open". M is the number of *profiles* with a connected or connecting pane.

### 9.5 TabBar (32px, chrome background)

**Tab:**
- 110–200px wide. Top border 2px: primary when active, transparent otherwise. Active tab uses the background colour; inactive tabs use muted text with accent hover.
- Contents, left to right: status dot, type icon (amber for sim), name, `SIM` badge, `+N` when the tab has N+1 panes, ✕ close button.
  - The close button is always visible at 70% on the active tab and appears on hover for others.
  - The colour tag is a 2px bar along the bottom.
- The tab shows the tab's *active* pane. Tooltip: `name (+N split)`.

**Interactions:**
- Left mouse-down selects. Middle-click closes.
- Context menu (selects the tab first): Duplicate in new tab, Reconnect (the tab's active pane), separator, Close tab, Close other tabs (disabled when only one tab), Close tabs to the right (disabled on the last tab).
- Drag to reorder:
  - Drag type `application/x-facterm-tab` carries the index.
  - The insertion index is the first tab whose midpoint is to the right of the cursor; a 2px primary marker shows it.
  - Dropping a sidebar session on the strip opens it as a new tab at that index.
- Vertical wheel scrolls the strip horizontally. The active tab is scrolled into view.
- A **+** button (32px) opens a new local terminal. Double-clicking the empty strip area does the same.

**Tab close behavior:** the next tab at the same index becomes active, else the previous one. The panes are destroyed, which closes their sessions.

### 9.6 Workspace, splits, panes

**Explorer column:**
- Shown when `tab.explorer` is set, there is an active pane, and the pane is not a Cisco sim.
- Width `explorerW`, default 340, clamped 200–640, followed by a 5px splitter.
- It always shows the active pane's session and is keyed by session id, so it remounts on reconnect.

**Pane area:**
- The layout tree is computed into fractional rectangles.
- **All panes of all tabs stay alive.** Panes in other tabs, or hidden by zoom, are kept but invisible. The Rust version must keep every terminal emulator and session alive regardless of visibility.

**Dividers** (one per split, hidden while zoomed):
- 6px hit area with a 1px line in white/10%, primary on hover. Column-resize cursor for `row` splits, row-resize for `col`.
- Dragging sets ratio = (pointer − region origin) / region size, clamped to [0.08, 0.92].
- Double-click resets the ratio to 0.5.

**Splitting** (`splitLeaf`): the target leaf becomes a split with ratio 0.5. The new pane goes second (right/bottom) unless `freshFirst`. The new pane becomes active and zoom is cleared.

**Closing a pane:** the sibling takes over the space. If the closed pane was active, the first remaining leaf becomes active. Zoom is cleared if it pointed at the closed pane. Removing the last pane closes the tab.

**Focus direction** (`neighbour`): among panes on the requested side (gap ≥ −ε) that overlap the active pane on the perpendicular axis (overlap > ε), pick the one with the smallest gap, then the largest overlap.

**Dropping a sidebar session on the pane area:**
- Zones: within a pane's rectangle, fx < 0.25 is left, fx > 0.75 is right, fy < 0.25 is top, fy > 0.75 is bottom, otherwise centre.
- A preview rectangle (primary border, primary/25% fill) covers half of the pane for edge zones, the whole pane for centre.
- Left/right split `row`; top/bottom split `col`. Left and top put the new pane first.
- Centre, or outside any pane, opens a new tab.
- Disabled while zoomed.

**Welcome screen** (no tabs; covers the pane area; accepts dropped sessions):
- Logo and "facterm".
- Buttons: [Local terminal], [New session…], and [Try simulated <first non-Cisco sim>] if one exists.
- A shortcut table (mod is ⌘ on mac, `Ctrl+Shift+` elsewhere): P go to session/command; N new session; T new local terminal; D split right; B toggle sidebar.
  - **BUG:** on non-mac it shows Ctrl+Shift+B for the sidebar, but that key is the explorer; the sidebar is Ctrl+B.
- Note text about SIM vs real sessions.

**PaneView:**
- Mouse-down focuses the pane.
- **Header** (20px; only when the tab has >1 pane and is not zoomed):
  - Background #16191d with text #d3d7dc when active, #101214 with #7c848d when inactive.
  - Contents: status dot, name, type label (`SSH` / `LOCAL` / `SIM`, SIM in amber), ✕ close pane.
  - The active pane gets a 1px primary/70% inner ring.
- **Overlays:**
  - `connecting`: "⟳ connecting" in the top-right corner, #7c848d.
  - `idle`: full cover (#0b0c0d) with a plug icon, "Not connected" and a [Connect] button.
  - `closed` / `error`: a bottom-right chip (#16191d, white/10% border, text #9aa2ab) with a dot (red for error, grey for closed), "Connection failed" or "Session closed", and [Reconnect `Enter`].
- **Find bar** (top-right, only in the active pane while `ui.find` is set):
  - Input (176px, placeholder "Find"). Typing searches incrementally; empty input clears highlights.
  - Enter: next. Shift+Enter: previous. Esc: close.
  - ▲ ▼ ✕ buttons.
  - Closing clears the decorations and refocuses the terminal.
- **Context menu:** Copy (disabled without a selection), Paste (from clipboard via bracketed paste), Select all, separator, Clear, Find…, separator, Split right, Split down (same profile), Reconnect, separator, Close pane (danger).
- **Fit and focus:**
  - Refit and send a resize on container size changes, font loading, visibility, rectangle and font-size changes. Ignored when the container is smaller than 20px.
  - When the pane becomes visible and active and find is not open, focus the terminal.
- **getBuffer** (used by AI, scan and export): every line of the active buffer (scrollback + screen) with trailing whitespace trimmed, joined with `\n`; multiple trailing newlines collapse to one.

**Session lifecycle per pane:**
- When `started` is set, and again on each `attempt` change: generate a new session id, register the data handler first, set status `connecting`, then open with the profile and the current cols/rows.
- An open error prints red text and sets status `error`.
- Cleanup closes that session.
- Status events find their pane by session id.
- Editing a saved profile does not update panes that are already open; they hold a snapshot.

### 9.7 Explorer (file pane)

**Empty states:**
- Not connected: "Connecting…" or "Connect to browse files."
- Session without a backend: "This session has no file view." (plus the error, if any).
- Before the first `info` response: "Opening file view…".

**Start path:** a per-session cache (module-level map keyed by session id), else `info.home`. Because a reconnect gets a new session id, it returns to home (**minor**).

**Header strip (20px):** dot and label.
- Simulated: amber background at 10%, "Simulated filesystem".
- SFTP: green dot, "SFTP · remote files".
- Local: grey dot, "Local files".
- Right side: "loading…" or "N items".

**Toolbar** (20px icon buttons): Parent (Backspace), Home, Refresh (F5) | Upload files…, Download selected (disabled with no selection), New folder, Delete selected (disabled with no selection) | cd here, Show/Hide dotfiles (Eye / EyeOff; default show).

**Path box:**
- Mono; selects all on focus.
- Enter navigates to the trimmed text (or reloads the current path if empty). Esc reverts and focuses the list.

**Error banner:** red, dismissable with ✕. Set by any failing operation.

**Columns:**

| column | shown | width | content |
|---|---|---|---|
| Name | always | flex | icon (blue folder or grey file) + mono name; dotfiles muted; link icon for symlinks |
| Size | always | 64px | right-aligned; blank for directories; `formatSize` |
| Modified | panel ≥ 300px | 108px | `YYYY-MM-DD HH:MM`, local time |
| Mode | panel ≥ 430px | 84px | |
| Owner | panel ≥ 430px | 56px | |

- Clicking a header sorts by it; clicking again flips the direction; another column resets to ascending. A ↑/↓ marker shows the current sort.
- Sorting always puts directories first. Name sorting uses localeCompare, numeric, case-insensitive.
- `formatSize`: < 1024 gives `N B`; otherwise `x.y KB/MB/GB/TB`, with no decimals once the value is ≥ 100.
- At most 4,000 rows are rendered. Rows are 20px tall.

**Selection:**
- Click selects one row and sets the anchor.
- Cmd/Ctrl-click toggles a row and sets the anchor.
- Shift-click selects the range from the anchor.
- Clicking empty space clears the selection.
- Selection is by name.

**Keys (list):**

| key | action |
|---|---|
| ↑ / ↓ | move (Shift extends the range) |
| Enter | open, when exactly one row is selected |
| Backspace or Alt+← | parent folder |
| Delete | delete selection |
| F2 | rename (single selection) |
| Cmd/Ctrl+A | select all |
| F5 or Cmd/Ctrl+R | refresh, keeping the selection |

**Open / double-click:** a directory navigates; a file downloads (save dialog).

**Context menu:**
- On a row (the row is selected first if it wasn't): Open/Download, Download…, separator, Rename (F2; disabled when more than one row is selected), Copy path, Delete… (Del, danger), separator.
- Always: Upload files…, New folder, Refresh (F5), cd here in terminal.
- **BUG:** the items capture the *previous* selection. Right-clicking an unselected row and choosing Delete or Download acts on the old selection. The disabled "Download…" item has a leftover `disabled:false`.

**Delete confirmation:**
- Title: `Delete “name”?` or `Delete N items?`.
- Message: "Folders are deleted with everything inside them. " when any folder is selected, then "This cannot be undone.", then for *non-simulated* backends a list of up to 6 names (+ "…"). The condition looks inverted.
- After deleting, reload.

**New folder / rename:** an inline input row, pre-filled with `new-folder` or the current name and fully selected. Enter commits; Esc or blur cancels. After success, reload and select the new name.

**Copy path:** the full joined path goes to the clipboard.

**cd here:** sends to the terminal, *with* Enter:
- POSIX: `cd -- '<path with ' escaped as '\''>'\r`
- Windows: `cd "<path>"\r` (cmd.exe does not switch drives without `/d`)
- Then focuses the terminal.
- **BUG:** the Linux sim treats `--` as the target directory, so cd-here always fails on sim sessions.

**Drag-and-drop from the OS:**
- Dropping on the list uploads to the current folder; dropping on a directory row uploads into it (the row gets an outline).
- Whole-panel overlay: "Drop to upload to <basename>".

**Auto-refresh:** when an upload for this session reaches `done`, reload, keeping the selection.

**Transfers section** (shown when this session has any transfers):
- Header "TRANSFERS · N active" and a "clear finished" link, which removes this session's non-active entries.
- The last 8 entries, each with an up/down icon, the name, and a state: `failed` (red), the total size (green), or `NN%`.
- Active entries have a 1px progress bar (5% width when total = 0). Errors show a red line.

Transfers are global state keyed by id, updated by events.

### 9.8 CommandPalette

**Layout:** a modal overlay (black/40%, 10vh from the top), 576px wide card. Input placeholder "Go to session, switch tab, run command…". Results list up to 50vh, rows 26px.

**Items:**
1. **Open tabs:** label = active pane name; detail `"<index> · <status>[ · N panes]"`; selects the tab.
2. **Saved sessions:** detail `SIM · <folder or 'top level'>`, or `[user@]host[ · folder]`; hint "Enter: new tab · Shift+Enter: split". Opens a new tab, or a split right with Shift.
3. A synthetic **"Local shell"** item ("this computer").
4. **Commands:** all except `palette.open`; hint = the platform shortcut; runs the command.

**Scoring:**
- An exact substring match scores 100 − index (+20 if at position 0).
- Otherwise a subsequence match: each character scores 1, plus the current streak of consecutive hits, plus 2 when it lands at a word start (after whitespace, `-`, `_`, `/`, `.`, or at position 0). A missing character scores 0.
- Final score = max(score(label), 0.8 × score(label + " " + detail)). Items scoring > 0 are kept.
- With a query: sorted by score descending, no group headers. Without a query: original order with group headers.

**Keys:**
- ↑ / ↓ move. The index resets to 0 when the query changes.
- Enter runs the item (Shift = alt). Esc or clicking the backdrop closes.
- The mouse-hover row becomes selected.
- The action runs after the palette closes, so focus returns to the terminal.

### 9.9 SessionDialog (create / edit)

**Layout:**
- Title "New session" or "Edit session".
- Type segmented control:
  - [SSH] (Server icon): "A real SSH connection, with SFTP file browsing."
  - [Local shell]: "A real shell on this computer."
  - [Simulated] (Flask icon): "A fake device that runs inside this app. No network connection is made."
- Under it, a hint line prefixed "REAL · " (muted) or "SIMULATED · " (amber box).
- Switching to SSH sets port 22. Switching to Simulated with no colour sets amber.

**Fields:**
- Name (autofocus, placeholder `core-router-1`).
- Folder (text with a datalist of existing folders, placeholder `Production/EU  (optional)`).
- Not local:
  - Host, labelled "Address (display only)" for sim (mono, placeholder 10.0.0.1).
  - Port (number, 72px).
  - Username (placeholder `admin`).
- Sim: Device type, either "Linux server (shell + files)" or "Cisco IOS router/switch (CLI)".
- SSH: Authentication [Password | Key file | SSH agent].
  - Password: masked field, labelled "Password (leave empty to type it in the terminal)".
  - Key file: path (mono, placeholder `~/.ssh/id_ed25519`) with a Browse button (open-file dialog with hidden files shown), and a masked Passphrase.
  - Agent: the note "Uses the keys loaded in your running SSH agent (SSH_AUTH_SOCK)."
- Colour tag: a "none" swatch plus the 6 TAG_COLORS swatches (16px; the selected one has a primary ring).

**Footer:** "Credentials are stored encrypted on this device only." and the buttons [Cancel], [Save], [Save & connect] (the default; Enter submits).

**Validation:**
- Name is non-empty.
- Host is non-empty unless the type is local.
- SSH: username is non-empty, and a key path is required for privateKey.
- Sim: username is optional and defaults to "admin" at runtime.

**Save:**
- Trims name and host and normalizes folder. flavor = form value (or linux) for sim, else undefined.
- Upserts the profile and adds folder ancestors. Save & connect also opens it in a new tab.
- New profiles get `crypto.randomUUID()`. Drafts can preset the folder.
- Fields from other types persist (for example the password stays after switching to local).

### 9.10 StatusBar (24px, chrome background, mono 2xs, muted)

**Left:**
- Status dot and status word (in foreground colour).
- Connection: `localhost` for local, else `[user@]host:port`.
- Kind: "SSH · real connection", "LOCAL shell", or "SIMULATED, no network" (amber, semibold).
- The pane error in red, if any.
- With no pane: "No session".

**Right:**
- "N transfer(s)" in primary, when any transfers are active (global).
- `cols×rows` of the active terminal, polled every 800ms.
- `<fontSize>px`.
- "N tab(s)".
- A kbd chip `⌘P` / `Ctrl+Shift+P` followed by "commands".

### 9.11 AIChatPanel (right side, 384px, sidebar background)

**Header:** a Bot icon in primary, then Settings and Close (✕) icon buttons.

**Notice bar:** shield icon and "Terminal context is redacted (IPs, passwords, keys) before it leaves your device."

**No settings saved:** centred text "Add your own OpenAI, Anthropic, or Gemini key — or point at a local model — to get started." and a [Configure AI Provider] button.

**Messages:**
- User: right-aligned, max 90% width, primary/15% background, plain text.
- Assistant: accent background, rendered as Markdown (GFM: tables, lists, headings, blockquote, links opening externally, inline code).
- Errors: red box with a warning icon. Errors are excluded from the history sent to the model.
- No auto-scroll (**HALF**). No typing indicator; the input and Send are disabled while sending.
- Messages survive closing and reopening the panel, but not an app restart.

**Code blocks:** on hover, two buttons appear:
- **Insert:** writes the block text (with one trailing `\n` stripped) to the active pane's session, without Enter, then focuses the terminal. Shows a ✓ for 1.5s.
  - **BUG:** embedded newlines in a multi-line block are sent too, so they *do* execute.
- **Copy:** copies to the clipboard; shows ✓ for 1.5s.

**Input:** placeholder "Ask about the current session...". Enter sends. The Send icon button sends.
- Each send captures the active pane's buffer at that moment as context.
- Settings are those loaded when the panel mounted, or updated by the dialog.

**AI settings dialog** ("Bring Your Own AI", "Your API key is encrypted and stored only on this device."):
- **Provider** buttons: Anthropic | OpenAI | Gemini | Local. The default for new settings is anthropic. Switching provider resets the model to that provider's default.
- **Base URL** (local only): default `http://localhost:11434/v1`, hint "Any OpenAI-compatible server: Ollama, LM Studio, llama.cpp, vLLM...".
- **API key** (masked):
  - Labelled "(optional)" for local.
  - Placeholders: "Leave blank if your server needs none" (local), `AIza...` (Gemini), `sk-...` (others).
- **Model** with examples:
  - openai: "gpt-4o-mini, gpt-4.1"
  - anthropic: "claude-sonnet-5, claude-haiku-4-5"
  - gemini: "gemini-2.5-flash, gemini-2.5-pro"
  - local: "The model name exactly as your server exposes it, e.g. llama3.1"
- **Save** is enabled when (local: baseUrl and model are non-empty) or (others: apiKey is non-empty). It stores `{provider, apiKey, model || default, baseUrl (local only)}`.
- The form state initializes once from the settings on first render and does not resync (**minor**).

### 9.12 DeviceAnalysisPanel (modal, 768px)

**Title:** a Zap icon (quick scan) or Radar icon (AI), "Device Analysis", and a pill "QUICK SCAN" or "AI" once a result exists.

**Export:** an [Export JSON] button when a result exists. It saves `<hostname or 'device'>-analysis.json` as pretty JSON with 2-space indent; for quick scan this includes `matched`.

**States:**
- Loading: spinner and "Analyzing session output...".
- Error: red warning icon and the message.

**Result** (scrolls at 70vh):
- Badges: Vendor, Model, OS, Hostname.
- **Interfaces** table: Name (mono), Status pill, IP address (or —), Description (or —).
  - Pill colours: up is success/15% with success text; down is destructive/15%; admin-down and unknown use muted.
- **Neighbor topology:** an SVG, 640×260.
  - The centre node is a 140×40 primary rectangle labelled with the hostname (or "This device"), truncated to 20 characters.
  - Neighbours are evenly spaced on a circle of radius min(w,h)/2 − 70, starting at the top. Each is a 120×32 card with the remote device name truncated to 18 characters.
  - Lines join each neighbour to the centre, labelled `local ↔ remote` (`?` if empty) at the midpoint.
  - With no neighbours: "No CDP/LLDP neighbor data found in this session."
- **Notes:** a bulleted list.

### 9.13 ContextMenu, Confirm and Prompt dialogs

**ContextMenu:**
- Card with a shadow, minimum width 176px, positioned at the cursor and clamped 4px inside the window.
- Items: label plus an optional right-aligned mono shortcut hint. Danger items use destructive text. Disabled items are at 40% opacity. Separators are 1px lines.
- Keys: ↑ / ↓ cycle through enabled items (wrapping); hover sets the highlight; Enter or click closes the menu, then runs the item; Esc closes.
- Also closes on an outside mouse-down, window blur, or any wheel event.

**Confirm dialog:** title, message (pre-line), [Cancel] and a confirm button (default label "OK"; destructive variant when `danger`). The confirm button is focused.

**Prompt dialog:** title, label, an input with the initial value selected, [Cancel] and [OK]. OK is disabled when the input is blank; the result is trimmed.

Closing either dialog any other way counts as cancel.

**Dialog chrome:** black/50% backdrop; card at 12% from the top, centred, default 448px wide.

**Buttons:**
- Heights: default 28px, sm 24px, icon 28px.
- Variants: default (primary), outline, ghost, destructive.
- Inputs: 28px, border, focus border primary.

---

## 10. Bugs and half-finished work (summary)

1. **Obfuscation:**
   - `enable secret 5 <hash>` and `password 7 <hash>` leak the hash.
   - `key=value` with no spaces is not redacted.
   - `-p X` produces false positives.
   - Long paths become `[REDACTED_TOKEN]`.
   - No IPv6 or hostname redaction.
2. The AI receives the whole 10k-line scrollback with no truncation.
3. `friendlyApiError` labels any message containing "model" as "model not found".
4. AI insert-to-terminal executes embedded newlines in multi-line blocks.
5. `view.theme` toggle is wrong under the `system` theme. The toolbar does not react to OS theme changes.
6. Idle (restored) SSH panes ignore Enter, contrary to the README.
7. Non-mac `view.sidebar` = Ctrl+B steals a shell key. The Welcome screen shows the wrong non-mac sidebar shortcut (Ctrl+Shift+B).
8. Explorer context menu acts on the stale selection. The delete-dialog filename list is shown only for non-sim backends (looks inverted).
9. Explorer "cd here" fails on sim Linux (`cd --`) and on cmd.exe across drives.
10. SSH output is decoded as UTF-8 per chunk, corrupting split multibyte characters.
11. The private key path has no `~` expansion. No Pageant on Windows. No UI to manage known hosts. TOFU stores the key before auth succeeds.
12. Windows local shell is effectively cmd.exe (COMSPEC first). Linux falls back to `/bin/zsh`.
13. **Linux sim:**
    - `rmdir` deletes files.
    - `mv` refuses to overwrite.
    - `grep -n` numbers the filtered lines.
    - `ping`/`traceroute` in pipes or redirects give "command not found".
    - `cat` on the backup tarballs dumps BEL bytes.
    - Only one file is supported for `grep`.
14. **Cisco sim:** a one-letter `e` or `l` logs out. The invalid-input caret position is fake. `clear` is offered by completion but not implemented. Hostnames are not resolved for ping.
15. Upload dialog combines openFile and openDirectory, which is unsupported on Win/Linux. Transfers have no cancel. Downloads run concurrently with no queue.
16. Sim VFS state is lost on every reconnect.
17. **Dead or unused code:**
    - `encryptionSeed` and `electron-updater`.
    - The renderer CSP `connect-src` (lists only OpenAI/Anthropic; irrelevant because fetches happen in main).
    - `DialogTrigger` and the button `active` variant.
    - `backend.stat` is only used by transfers.
18. Editing a saved profile does not update open panes. Deleting a profile leaves restored tabs using the stale snapshot.
19. The sidebar "open" count counts profiles, not panes. All local shells share profile id `local`.
20. The explorer cwd cache is keyed by session id, so it resets on reconnect.
21. The store key `netpet-local-v1` is hard-coded in the source, so this "encryption" is obfuscation only. Consider the OS keychain in Rust, but keep a reader for the existing `netpet-config.json`.
22. The localStorage UI, workspace and expanded-folder state lives in Chromium LevelDB and cannot practically be migrated. A Rust app will start with fresh UI and workspace state unless a one-time importer is written.
