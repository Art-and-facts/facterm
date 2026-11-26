# facterm

A dense, keyboard-first SSH / SFTP workstation for DevOps, networking and infrastructure engineers. Inspired by MobaXterm's information-dense layout, with a flat graphite look and a JetBrains Mono terminal.

## Real vs. simulated

facterm is explicit about what is real:

| Type                  | What it is                                                                                           | Network?  |
| --------------------- | ---------------------------------------------------------------------------------------------------- | --------- |
| **SSH**               | A real SSH connection (`ssh2`) with a real SFTP file explorer on the same connection                 | Yes       |
| **Local shell**       | A real shell on this computer (`node-pty`)                                                           | No        |
| **Simulated** (`SIM`) | A fake Linux server or Cisco IOS–style device that runs inside the app, with an in-memory filesystem | **Never** |

Simulated sessions carry an amber `SIM` badge in the sidebar, tabs, pane headers and status bar, and their explorer says "Simulated filesystem". Four are seeded on first run (`Simulated Lab/`) so the app is explorable without a server; they are ordinary sessions you can delete.

## Features

- **Sessions sidebar**: folders (nested), search/filter, drag a session into a folder, colour tags, live connection indicators, full keyboard navigation (arrows, Enter, F2, Delete, `/` to filter).
- **Tabs and splits**: draggable tabs, split right/down, resizable panes, maximize a pane, drag a session onto a pane edge to split. Sessions survive tab switches and re-layouts.
- **SFTP explorer** (SSH, local and simulated Linux sessions): browse, sort, multi-select, upload (button or drag files in), download files _and folders_, rename, delete, new folder, copy path, "cd here in the terminal". Overwrites ask first.
- **Terminal**: near-black surface, JetBrains Mono, find (`Cmd/Ctrl+F`), font zoom, an output highlighter for IPs, MACs, errors and status words (an overlay: the byte stream is never altered, and real ANSI colours always win).
- **SSH details**: password, key file or SSH agent auth; keyboard-interactive prompts (passwords/OTP) are answered right in the terminal; host keys are trusted on first use and a _changed_ key is refused.
- **Command palette** (`Cmd+P` / `Ctrl+Shift+P`): jump to any saved session or open tab, or run any command.
- **Persistent workspace**: tabs and split layouts are restored on launch. SSH panes wait for you to reconnect (Enter) rather than auto-connecting.
- **AI assistant** (bring your own key: Anthropic, OpenAI, Gemini or a local OpenAI-compatible server) and an offline device **Quick scan**. Terminal text is redacted (public IPs, secrets, keys) in the main process before it leaves the machine.

## Shortcuts

macOS uses `Cmd`; Windows/Linux use `Ctrl+Shift` (bare `Ctrl+letter` stays with your shell). The full list is in the command palette and the app menu.

|                              | macOS                   | Windows / Linux                 |
| ---------------------------- | ----------------------- | ------------------------------- |
| Palette                      | `Cmd+P`                 | `Ctrl+Shift+P`                  |
| New session / local terminal | `Cmd+N` / `Cmd+T`       | `Ctrl+Shift+N` / `Ctrl+Shift+T` |
| Split right / down           | `Cmd+D` / `Cmd+Shift+D` | `Ctrl+Shift+D` / `Ctrl+Shift+E` |
| Close pane / tab             | `Cmd+W` / `Cmd+Shift+W` | `Ctrl+Shift+W` / `Ctrl+Shift+Q` |
| Switch tab                   | `Ctrl+Tab`, `Cmd+1…9`   | `Ctrl+Tab`, `Alt+1…9`           |
| Focus pane                   | `Cmd+Alt+Arrows`        | `Ctrl+Alt+Arrows`               |
| Sidebar / explorer           | `Cmd+B` / `Cmd+E`       | `Ctrl+B` / `Ctrl+Shift+B`       |
| Find / clear                 | `Cmd+F` / `Cmd+K`       | `Ctrl+Shift+F` / `Ctrl+Shift+K` |

## Stack

Electron + React (Vite) + TypeScript, xterm.js, ssh2, node-pty, zustand, electron-store, Tailwind CSS.

## Getting started

```sh
npm install
npm run dev        # launch the app in development
npm run build      # production build (out/)
npm run typecheck
```

## Project layout

```
src/
  main/        Electron main process
    ssh.ts, pty.ts, sim/    the three session kinds (all speak the same wire format)
    fs/                     file backends: SFTP, local, (sim/simFs.ts)
    transfers.ts            upload/download engine with progress events
    menu.ts                 native menu built from shared/commands.ts
  preload/     contextBridge API exposed to the renderer as window.api
  renderer/    React UI (toolbar, sidebar, tabs, panes, explorer, palette)
  shared/      Types, command table, path helpers, device parsers, obfuscation
```

## Security notes

- Sessions (including saved passwords/passphrases) and AI keys are stored locally via `electron-store` with an encryption key (see `src/main/store.ts`); secrets are never written to the renderer's localStorage.
- Existing data from the app's earlier name ("netpet") is picked up automatically: the user-data folder and store keys are intentionally unchanged.
- Before any terminal content reaches an AI provider it passes through `src/shared/obfuscate.ts`, in the main process, so it can't be bypassed from the renderer.
