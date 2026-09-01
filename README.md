# NetPet
Ethical AI-Powered terminal for Networking

## Stack
Electron + React (Vite) + TypeScript, xterm.js, ssh2, electron-store, Tailwind CSS.

## Getting started

```sh
npm install
npm run dev        # launch the app in development
npm run build       # production build (out/)
npm run typecheck
```

## Project layout

```
src/
  main/        Electron main process (window, IPC, SSH sessions, AI calls)
  preload/     contextBridge API exposed to the renderer as window.api
  renderer/    React UI (sidebar, xterm.js terminal, AI chat panel)
  shared/      Types + the terminal-buffer obfuscation utility
```

## Security notes

- SSH profiles and AI provider API keys are stored locally via `electron-store` with an encryption key — see `src/main/store.ts`.
- Before any terminal content reaches an AI provider, it passes through `src/shared/obfuscate.ts`, which redacts non-RFC1918 IP addresses, passwords/secrets, and cryptographic key material. This runs in the main process (`src/main/ai.ts`) so it can't be bypassed from the renderer.
