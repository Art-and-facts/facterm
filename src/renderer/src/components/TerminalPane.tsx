import { forwardRef, useEffect, useImperativeHandle, useRef } from 'react'
import { Terminal as XTerm } from '@xterm/xterm'
import { FitAddon } from '@xterm/addon-fit'
import { WebLinksAddon } from '@xterm/addon-web-links'
import { SearchAddon } from '@xterm/addon-search'
import type { SshProfile } from '../../../shared/types'

export type SessionStatus = 'connecting' | 'connected' | 'closed' | 'error'

export interface TerminalSession {
  id: string
  kind: 'local' | 'ssh'
  title: string
  profile?: SshProfile
}

export interface TerminalPaneHandle {
  getBuffer: () => string
  findNext: (term: string) => void
  findPrevious: (term: string) => void
  clear: () => void
  focus: () => void
  /** Types text at the current prompt without pressing Enter — the human still decides whether to run it. */
  write: (data: string) => void
}

interface TerminalPaneProps {
  session: TerminalSession
  active: boolean
  onStatusChange: (id: string, status: SessionStatus, error?: string) => void
}

// The terminal glass always renders dark — amber phosphor on graphite,
// echoing VT220/IBM 3278 terminals — regardless of the app's light/dark
// theme. ANSI green/red/yellow keep their real signal meaning (up/down/
// warning) rather than being overridden by the brand color.
const XTERM_THEME = {
  background: '#0a0c0f',
  foreground: '#ece8e1',
  cursor: '#f2a93b',
  cursorAccent: '#0a0c0f',
  selectionBackground: '#f2a93b33',
  black: '#1a1c22',
  red: '#f1584f',
  green: '#35d08d',
  yellow: '#f2a93b',
  blue: '#6fa8ff',
  magenta: '#c893ff',
  cyan: '#5fd9d1',
  white: '#ece8e1',
  brightBlack: '#5b6270',
  brightRed: '#ff8b86',
  brightGreen: '#5fe8ac',
  brightYellow: '#ffc766',
  brightBlue: '#8fbeff',
  brightMagenta: '#dab3ff',
  brightCyan: '#8be8e1',
  brightWhite: '#ffffff'
}

const TerminalPane = forwardRef<TerminalPaneHandle, TerminalPaneProps>(function TerminalPane(
  { session, active, onStatusChange },
  ref
) {
  const containerRef = useRef<HTMLDivElement>(null)
  const xtermRef = useRef<XTerm | null>(null)
  const fitAddonRef = useRef<FitAddon | null>(null)
  const searchAddonRef = useRef<SearchAddon | null>(null)
  const sessionIdRef = useRef<string | null>(null)

  useImperativeHandle(ref, () => ({
    getBuffer: () => (xtermRef.current ? getBufferText(xtermRef.current) : ''),
    findNext: (term: string) => searchAddonRef.current?.findNext(term),
    findPrevious: (term: string) => searchAddonRef.current?.findPrevious(term),
    clear: () => xtermRef.current?.clear(),
    focus: () => xtermRef.current?.focus(),
    write: (data: string) => {
      if (sessionIdRef.current) window.api.terminal.write(sessionIdRef.current, data)
    }
  }))

  // Mount xterm.js and open the underlying session exactly once for this tab's lifetime.
  useEffect(() => {
    if (!containerRef.current) return
    let cancelled = false
    let removeDataListener: (() => void) | undefined
    let removeClosedListener: (() => void) | undefined

    const term = new XTerm({
      cursorBlink: true,
      cursorStyle: 'bar',
      fontFamily: '"IBM Plex Mono", Menlo, Consolas, "SFMono-Regular", monospace',
      fontSize: 13.5,
      lineHeight: 1.35,
      letterSpacing: 0.2,
      theme: XTERM_THEME,
      scrollback: 8000,
      allowTransparency: false,
      drawBoldTextInBrightColors: true
    })
    const fitAddon = new FitAddon()
    const searchAddon = new SearchAddon()
    term.loadAddon(fitAddon)
    term.loadAddon(new WebLinksAddon())
    term.loadAddon(searchAddon)

    term.open(containerRef.current)
    fitAddon.fit()

    xtermRef.current = term
    fitAddonRef.current = fitAddon
    searchAddonRef.current = searchAddon

    // Cmd+C / Ctrl+Shift+C copies the selection instead of being sent to
    // the shell as ^C; Cmd+V / Ctrl+Shift+V pastes from the system
    // clipboard. Routed through Electron's native clipboard (via preload)
    // rather than navigator.clipboard, which needs a permission prompt
    // Electron doesn't grant by default.
    term.attachCustomKeyEventHandler((event) => {
      if (event.type !== 'keydown') return true
      const isMac = navigator.platform.toUpperCase().includes('MAC')
      const copyChord = isMac
        ? event.metaKey && !event.shiftKey && event.key === 'c'
        : event.ctrlKey && event.shiftKey && event.key === 'C'
      const pasteChord = isMac
        ? event.metaKey && !event.shiftKey && event.key === 'v'
        : event.ctrlKey && event.shiftKey && event.key === 'V'

      if (copyChord && term.hasSelection()) {
        window.api.clipboard.writeText(term.getSelection())
        return false
      }
      if (pasteChord) {
        const text = window.api.clipboard.readText()
        if (text && sessionIdRef.current) window.api.terminal.write(sessionIdRef.current, text)
        return false
      }
      return true
    })

    const resizeObserver = new ResizeObserver(() => {
      fitAddon.fit()
      if (sessionIdRef.current) {
        window.api.terminal.resize(sessionIdRef.current, term.cols, term.rows)
      }
    })
    resizeObserver.observe(containerRef.current)

    document.fonts.ready.then(() => fitAddon.fit()).catch(() => {})

    async function start(): Promise<void> {
      onStatusChange(session.id, 'connecting')
      try {
        const sessionId =
          session.kind === 'local'
            ? await window.api.terminal.openLocal(term.cols, term.rows)
            : await window.api.terminal.openSsh(session.profile!, term.cols, term.rows)

        if (cancelled) {
          window.api.terminal.close(sessionId)
          return
        }
        sessionIdRef.current = sessionId
        onStatusChange(session.id, 'connected')

        removeDataListener = window.api.terminal.onData(({ sessionId: id, data }) => {
          if (id === sessionId) term.write(data)
        })
        removeClosedListener = window.api.terminal.onClosed(({ sessionId: id, error }) => {
          if (id !== sessionId) return
          term.writeln(`\r\n\x1b[31m● session closed${error ? `: ${error}` : ''}\x1b[0m`)
          sessionIdRef.current = null
          onStatusChange(session.id, error ? 'error' : 'closed', error)
        })

        term.onData((data) => {
          if (sessionIdRef.current === sessionId) window.api.terminal.write(sessionId, data)
        })
      } catch (err) {
        if (!cancelled) {
          const message = (err as Error).message
          term.writeln(`\r\n\x1b[31mFailed to connect: ${message}\x1b[0m`)
          onStatusChange(session.id, 'error', message)
        }
      }
    }

    void start()

    return () => {
      cancelled = true
      resizeObserver.disconnect()
      removeDataListener?.()
      removeClosedListener?.()
      if (sessionIdRef.current) {
        window.api.terminal.close(sessionIdRef.current)
        sessionIdRef.current = null
      }
      term.dispose()
      xtermRef.current = null
    }
    // Intentionally run once per mounted tab — the session must survive tab switches.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  // Re-fit and refocus whenever this pane becomes the active tab.
  useEffect(() => {
    if (active) {
      fitAddonRef.current?.fit()
      xtermRef.current?.focus()
      if (sessionIdRef.current && xtermRef.current) {
        window.api.terminal.resize(
          sessionIdRef.current,
          xtermRef.current.cols,
          xtermRef.current.rows
        )
      }
    }
  }, [active])

  return (
    <div
      className="h-full w-full"
      style={{ display: active ? 'block' : 'none' }}
    >
      <div ref={containerRef} className="h-full w-full px-3 py-2" />
    </div>
  )
})

export default TerminalPane

function getBufferText(term: XTerm): string {
  const buffer = term.buffer.active
  const lines: string[] = []
  for (let i = 0; i < buffer.length; i++) {
    lines.push(buffer.getLine(i)?.translateToString(true) ?? '')
  }
  return lines.join('\n')
}
