import * as pty from 'node-pty'
import os from 'os'
import { chmodSync, existsSync } from 'fs'
import { join } from 'path'
import type { WebContents } from 'electron'
import { localBackend } from './fs/local'
import { makeEmitter, type LiveSession } from './sessions'

/**
 * npm drops the executable bit from node-pty's prebuilt `spawn-helper`,
 * which makes every spawn fail with "posix_spawnp failed". Restore it once.
 */
let helperFixed = false
function ensureSpawnHelper(): void {
  if (helperFixed || process.platform === 'win32') return
  helperFixed = true
  const roots = [
    join(__dirname, '../../node_modules/node-pty'),
    join(process.resourcesPath ?? '', 'app.asar.unpacked/node_modules/node-pty')
  ]
  for (const root of roots) {
    for (const dir of [`prebuilds/${process.platform}-${process.arch}`, 'build/Release']) {
      const helper = join(root, dir, 'spawn-helper')
      try {
        if (existsSync(helper)) chmodSync(helper, 0o755)
      } catch {
        // Read-only install: nothing we can do, node-pty will report the failure.
      }
    }
  }
}

function defaultShell(): string {
  if (process.platform === 'win32') return process.env.COMSPEC || 'powershell.exe'
  const shell = process.env.SHELL
  return shell && existsSync(shell) ? shell : '/bin/zsh'
}

export function openLocal(
  sessionId: string,
  sender: WebContents,
  cols: number,
  rows: number
): LiveSession {
  const out = makeEmitter(sender, sessionId)
  ensureSpawnHelper()
  const proc = pty.spawn(defaultShell(), process.platform === 'win32' ? [] : ['-l'], {
    name: 'xterm-256color',
    cols,
    rows,
    cwd: os.homedir(),
    env: { ...process.env, TERM_PROGRAM: 'facterm', COLORTERM: 'truecolor' } as Record<
      string,
      string
    >
  })

  let closed = false
  proc.onData((data) => out.data(data))
  proc.onExit(() => {
    if (closed) return
    closed = true
    out.status('closed')
  })
  out.status('connected')

  return {
    write: (data) => proc.write(data),
    resize: (c, r) => {
      try {
        proc.resize(c, r)
      } catch {
        // The pty may already have exited; ignore stale resize requests.
      }
    },
    close: () => {
      closed = true
      proc.kill()
    },
    backend: async () => localBackend
  }
}
