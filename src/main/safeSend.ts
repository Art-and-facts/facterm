import type { WebContents } from 'electron'

/**
 * SSH/pty events arrive asynchronously and can fire after the window (and its
 * webContents) has already been destroyed during app shutdown — sending on a
 * destroyed WebContents throws synchronously, so every session event must go
 * through this guard instead of calling `sender.send` directly.
 */
export function safeSend(sender: WebContents, channel: string, payload: unknown): void {
  if (!sender.isDestroyed()) sender.send(channel, payload)
}
