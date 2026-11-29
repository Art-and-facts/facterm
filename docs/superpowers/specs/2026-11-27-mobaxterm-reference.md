# MobaXterm 26.6 reference (feature inventory and session format)

This document is for building facterm's MobaXterm session importer and for deciding feature scope. It contains no MobaXterm code or artwork.

## Where the evidence came from

- Static analysis of `MobaXterm_Portable_v26.6/MobaXterm_Personal_26.6.exe`. The .exe was never run.
- Sources used: strings, the embedded Delphi forms, and disassembly of the session loader `ChargerLaSession`.
- **[BIN]** means confirmed from the binary. **[KNOW]** means from memory or inference.

## Session storage (MobaXterm.ini / .mxtsessions)

### File layout

- The file is INI. Root sessions are in `[Bookmarks]`. Each folder gets its own `[Bookmarks_N]` section. **[BIN]**
- Each section starts with `SubRep=<folder path, \-separated>` and `ImgNum=<icon>`. After that comes one `SessionName=<line>` per session. **[BIN]**
- Passwords are encrypted with MobaXterm's master password. Do not import them.

### The session line

```
Name= #<ImgNum>#<type>%<conn fields…>#<terminal fields…>#<startMode>#<comment>#<tabColor>
```

- Split the line on `#` first, then split each `#` section on `%`. **[BIN]**
- Booleans are `-1` (true) and `0` (false). Combo boxes store the selected item's index. **[BIN]**
- `#` sections 3–6 are optional. MobaXterm's own importer writes only sections 0–2.
- Section 3 holds the terminal fields: font, size, colours, terminal type, log dir, and so on. Index 13 is the terminal type, 35 the syntax-highlight index (3 = Cisco), 32/33 cols/rows.
- In slot 16, the token `_Std_Colors_0_` expands to 16 colour values. This shifts every later index, so the parser must expand it before reading those fields.

**Type numbers** (index 0 of the connection fields) **[BIN]:**

| Type | Number |
|---|---|
| SSH | 0 |
| Telnet | 1 |
| Rsh | 2 |
| XDMCP | 3 |
| RDP | 4 |
| VNC | 5 |
| FTP | 6 |
| SFTP | 7 |
| Serial | 8 |
| File | 9 |
| Shell | 10 |
| Browser | 11 |
| Mosh | 12 |
| S3 | 13 |
| WSL | 14 |

### Escapes inside fields **[BIN]**

| Escape | Character | Notes |
|---|---|---|
| `__PERCENT__` | `%` | |
| `__DIEZE__` | `#` | |
| `__EQUAL__` | `=` | |
| `__PTVIRG__` | `;` | |
| `__DBLQUO__` | `"` | |
| `__PIPE__` | `\|` | |
| `__POURCENT__` | `%` | Only in shell scripts |
| `__DBLDOT__` | `:` | Second-level escape; probably used in multi-jump-host lists **[KNOW]** |

### SSH connection fields (type 0) **[BIN]**

| Index | Field | Index | Field |
|---|---|---|---|
| 1 | host | 11 | do not exit after command |
| 2 | port | 13 | remote environment |
| 3 | user | 14 | private key path |
| 5 | X11 forwarding | 15 | gateway private key |
| 6 | compression | 19 | proxy type (0 None, 1 Socks4, 2 Socks5, 3 Http, 4 Telnet, 5 Local cmd, 6 SSH forwarding, 7 SSH cmd) |
| 7 | execute command | 20 | proxy host |
| 8 | gateway host | 21 | proxy port |
| 9 | gateway port | 22 | proxy login |
| 10 | gateway user | 26 | local proxy command |

Example line, as written by MobaXterm's importer:

```
 #109#0%HOST%PORT%USER% %-1%-1%CMD%GW%22%GWUSER%0%-1%0%KEY%%-1%0%0%PTYPE%PHOST%PPORT%PLOGIN%0%-1%2%PCMD%0%%%%0%-1%-1%0%%
```

### Telnet connection fields (type 1) **[BIN]**

| Index | Field |
|---|---|
| 1 | host |
| 2 | port |
| 3 | user |
| 4 | extra options |
| 5 | client |
| 6–9 | gateway host/port/user/key |
| 11–15 | proxy type/host/port/login/command |
| 16 | negotiation mode |
| 17 | Return sends telnet newline |
| 18 | keepalive |

### Serial connection fields (type 8) **[BIN]**

| Index | Field | Encoding |
|---|---|---|
| 1 | COM port | Item index − 1. Item 0 means "choose at start" |
| 2 | speed | Index into `[1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200, 460800, 921600, 230400]`. Values > 100000 are a custom speed: baud = value − 1000000 |
| 3 | data bits | Index: 0=5 … 3=8 |
| 4 | stop bits | Index: 0=1, 1=2 |
| 5 | parity | Index: None/Odd/Even/Mark/Space |
| 6 | flow control | Index: None, Xon/Xoff, Rts/Cts, Dsr/Dtr |
| 7 | engine | |
| 8 | COM port name | Text. Prefer this over index 1 when present |

### Other types

- **RDP (4), VNC (5), FTP (6), SFTP (7):** facterm v1 imports these as "unsupported" placeholders. It keeps the name, host, port and user, so nothing is lost.
- **SFTP (7):** maps to an SSH session.

### Test fixture

- The mapping above is decoded from the binary but has not been checked against a real export.
- Test fixtures should come from a real `.mxtsessions` exported by the user.

## Feature inventory (summary)

- **Session types:** SSH, Telnet, Rsh, XDMCP, RDP, VNC, FTP, SFTP, Serial, File, Shell, Browser, Mosh, S3, WSL.
- **SSH options:**
  - Jump hosts: multiple per session.
  - Proxy: SOCKS4/5, HTTP, local command.
  - X11 forwarding, compression, agent forwarding, cipher/KEX ordering.
  - Keepalive every 60 s.
- **Serial:** speeds 1200–921600 plus custom; data bits 5–8; stop bits 1/2; parity N/O/E/M/S; flow control none/XON/RTS/DSR. The serial tab points users to the built-in TFTP server.
- **Tools:**
  - SSH tunnel manager: local, remote and dynamic forwards, with autostart.
  - Servers: TFTP, FTP, HTTP, SSH, Telnet, NFS, VNC, Cron, Iperf. Each has a timeout and "prompt before accept".
  - Network scanner and port scanner. Ping. Wake-on-LAN. Open ports list. Packet capture.
  - Key generator and SSH agent.
  - Remote monitoring bar.
  - MultiExec.
  - Macros: keystrokes, sleep, "wait for pattern", hotkeys.
  - Text editor, diff, credential manager.
- **Terminal:**
  - Tabs, including detach/reattach.
  - Split: 2 vertical, 2 horizontal, or 4.
  - Find, save/print output.
  - Paste delay and right-click paste.
  - Logging with filename templates and timestamps.
  - Syntax highlighting: Cisco, Unix, standard, plus 8 user regex schemes.
  - Reconnect prompt at session end.
- **Layout:**
  - Menu bar and a large-icon toolbar.
  - Left sidebar with vertical tabs: Sessions, Tools, Macros, Sftp.
  - Home tab.
  - Per-SSH remote monitoring footer.

### Recommended ranking for network engineers

1. SSH
2. Session tree and import
3. Serial
4. Telnet
5. Jump hosts and proxy
6. Tabs and splits
7. MultiExec
8. Logging
9. Cisco highlighting
10. Tunnels
11. TFTP
12. Macros with wait-for-pattern
13. Paste safety
14. SFTP follows the terminal's current folder
15. Credential store
16. Scanners
17. Ping, traceroute and WoL
18. Find and save output
19. Per-session terminal profiles
20. Embedded servers
