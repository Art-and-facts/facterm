import { useWorkspace } from '@renderer/store/workspace'

/**
 * One global subscription per event kind, routed by session id. Panes
 * register their handler *before* asking main to open a session, so the
 * first banner/prompt bytes can never be missed.
 */
const dataHandlers = new Map<string, (data: string) => void>()

export function onSessionData(sessionId: string, handler: (data: string) => void): () => void {
  dataHandlers.set(sessionId, handler)
  return () => dataHandlers.delete(sessionId)
}

let started = false
export function startSessionBus(): void {
  if (started) return
  started = true
  window.api.terminal.onData(({ sessionId, data }) => dataHandlers.get(sessionId)?.(data))
  window.api.terminal.onStatus(({ sessionId, status, error }) => {
    const { panes, setPaneStatus } = useWorkspace.getState()
    const pane = Object.values(panes).find((p) => p.sessionId === sessionId)
    if (pane) setPaneStatus(pane.id, status, error)
  })
  window.api.fs.onTransfer((e) => useWorkspace.getState().setTransfer(e))
}
