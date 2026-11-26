import type { WebContents } from 'electron'
import type { SessionStatus } from '../shared/types'
import type { FileBackend } from './fs/backend'
import { safeSend } from './safeSend'

/** One live terminal session, whatever is on the other end of it. */
export interface LiveSession {
  write(data: string): void
  resize(cols: number, rows: number): void
  close(): void
  /** Resolves to null when this session has no file view (e.g. a router CLI). */
  backend(): Promise<FileBackend | null>
}

/** Helpers that tag every outbound event with the renderer-chosen session id. */
export interface Emitter {
  data(text: string): void
  status(status: SessionStatus, error?: string): void
}

export function makeEmitter(sender: WebContents, sessionId: string): Emitter {
  return {
    data: (data) => safeSend(sender, 'terminal:data', { sessionId, data }),
    status: (status, error) => safeSend(sender, 'terminal:status', { sessionId, status, error })
  }
}

const registry = new Map<string, LiveSession>()

export function register(id: string, session: LiveSession): void {
  registry.set(id, session)
}

export function get(id: string): LiveSession | undefined {
  return registry.get(id)
}

export function close(id: string): void {
  const session = registry.get(id)
  registry.delete(id)
  session?.close()
}

export function closeAll(): void {
  for (const id of Array.from(registry.keys())) close(id)
}
