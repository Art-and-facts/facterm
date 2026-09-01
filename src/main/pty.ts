import * as pty from 'node-pty'
import { randomUUID } from 'crypto'
import os from 'os'
import type { WebContents } from 'electron'
import { safeSend } from './safeSend'

interface LocalSession {
  proc: pty.IPty
}

const sessions = new Map<string, LocalSession>()

function defaultShell(): string {
  if (process.platform === 'win32') return process.env.COMSPEC || 'powershell.exe'
  return process.env.SHELL || '/bin/zsh'
}

export function open(sender: WebContents, cols: number, rows: number): string {
  const sessionId = randomUUID()

  const proc = pty.spawn(defaultShell(), [], {
    name: 'xterm-256color',
    cols,
    rows,
    cwd: os.homedir(),
    env: process.env as Record<string, string>
  })

  sessions.set(sessionId, { proc })

  proc.onData((data) => {
    safeSend(sender, 'terminal:data', { sessionId, data })
  })
  proc.onExit(() => {
    safeSend(sender, 'terminal:closed', { sessionId })
    sessions.delete(sessionId)
  })

  return sessionId
}

export function write(sessionId: string, data: string): void {
  sessions.get(sessionId)?.proc.write(data)
}

export function resize(sessionId: string, cols: number, rows: number): void {
  try {
    sessions.get(sessionId)?.proc.resize(cols, rows)
  } catch {
    // The pty may have already exited; ignore stale resize requests.
  }
}

export function close(sessionId: string): void {
  const session = sessions.get(sessionId)
  if (!session) return
  session.proc.kill()
  sessions.delete(sessionId)
}

export function closeAll(): void {
  for (const id of Array.from(sessions.keys())) close(id)
}
