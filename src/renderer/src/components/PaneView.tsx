import { useEffect, useRef, useState } from 'react'
import { Terminal as XTerm } from '@xterm/xterm'
import { FitAddon } from '@xterm/addon-fit'
import { WebLinksAddon } from '@xterm/addon-web-links'
import { SearchAddon } from '@xterm/addon-search'
import { ChevronDown, ChevronUp, Loader2, Plug, X } from 'lucide-react'
import { useWorkspace } from '@renderer/store/workspace'
import { onSessionData } from '@renderer/lib/sessionBus'
import { registerPane } from '@renderer/lib/paneRegistry'
import { attachHighlighter, type Highlighter } from '@renderer/lib/highlight'
import { showMenu } from '@renderer/components/ContextMenu'
import { Input } from '@renderer/components/ui/input'
import { cn } from '@renderer/lib/utils'

// The terminal is always near-black, in either app theme. ANSI colours are
// the familiar muted-but-legible set so prompts and `ls` read at a glance.
const XTERM_THEME = {
  background: '#0b0c0d',
  foreground: '#d3d7dc',
  cursor: '#d3d7dc',
  cursorAccent: '#0b0c0d',
  selectionBackground: '#2f5f9a88',
  black: '#1b1d20',
  red: '#e5766d',
  green: '#7fbf7a',
  yellow: '#d6b35a',
  blue: '#5c9de0',
  magenta: '#b58be0',
  cyan: '#5fb3c9',
  white: '#d3d7dc',
  brightBlack: '#5d646c',
  brightRed: '#f0928a',
  brightGreen: '#9fd69b',
  brightYellow: '#e6c97a',
  brightBlue: '#82b6ec',
  brightMagenta: '#c9a8ec',
  brightCyan: '#86cbdb',
  brightWhite: '#f2f4f6'
}

const FIND_COLORS = {
  matchBackground: '#5a4a1a',
  matchOverviewRuler: '#d6b35a',
  activeMatchBackground: '#9a7a1c',
  activeMatchColorOverviewRuler: '#e6c97a'
}

const isMac = window.api.platform === 'darwin'

interface Props {
  paneId: string
  /** Fractional rect inside the panes area; null = not on screen. */
  rect: { x: number; y: number; w: number; h: number } | null
  active: boolean
  showHeader: boolean
}

const TYPE_LABEL = { ssh: 'SSH', local: 'LOCAL', sim: 'SIM' } as const

export default function PaneView({ paneId, rect, active, showHeader }: Props): React.JSX.Element {
  const pane = useWorkspace((s) => s.panes[paneId])
  const fontSize = useWorkspace((s) => s.ui.fontSize)
  const highlight = useWorkspace((s) => s.ui.highlight)
  const findOpen = useWorkspace((s) => s.ui.find)
  const focusPane = useWorkspace((s) => s.focusPane)
  const closePane = useWorkspace((s) => s.closePane)
  const reconnect = useWorkspace((s) => s.reconnect)
  const setUi = useWorkspace((s) => s.setUi)

  const hostRef = useRef<HTMLDivElement>(null)
  const termRef = useRef<XTerm | null>(null)
  const fitRef = useRef<FitAddon | null>(null)
  const searchRef = useRef<SearchAddon | null>(null)
  const highlighterRef = useRef<Highlighter | null>(null)
  const sessionRef = useRef<string | null>(null)
  const visibleRef = useRef(false)
  const [findText, setFindText] = useState('')
  const findInputRef = useRef<HTMLInputElement>(null)

  const visible = rect !== null

  const fit = (): void => {
    const el = hostRef.current
    const term = termRef.current
    if (!el || !term || el.clientWidth < 20 || el.clientHeight < 20) return
    fitRef.current?.fit()
    if (sessionRef.current) window.api.terminal.resize(sessionRef.current, term.cols, term.rows)
  }

  // ---- terminal instance: created once per pane ------------------------------
  useEffect(() => {
    const el = hostRef.current!
    const term = new XTerm({
      cursorBlink: true,
      cursorStyle: 'block',
      cursorInactiveStyle: 'outline',
      fontFamily: '"JetBrains Mono", Menlo, Consolas, monospace',
      fontSize: useWorkspace.getState().ui.fontSize,
      lineHeight: 1.2,
      letterSpacing: 0,
      theme: XTERM_THEME,
      scrollback: 10000,
      allowProposedApi: true,
      drawBoldTextInBrightColors: false,
      macOptionIsMeta: true,
      allowTransparency: false
    })
    const fitAddon = new FitAddon()
    const search = new SearchAddon()
    term.loadAddon(fitAddon)
    term.loadAddon(search)
    term.loadAddon(new WebLinksAddon((_e, uri) => window.open(uri)))
    term.open(el)
    termRef.current = term
    fitRef.current = fitAddon
    searchRef.current = search
    highlighterRef.current = attachHighlighter(term, useWorkspace.getState().ui.highlight)

    // The native Edit menu (macOS) copies from the focused textarea, so keep
    // the hidden xterm textarea in sync with the terminal selection.
    const selSub = term.onSelectionChange(() => {
      const ta = term.textarea
      const text = term.getSelection()
      // Only while the terminal itself has focus: search matches are selected
      // programmatically and must not pull focus out of the Find box.
      if (ta && text && document.activeElement === ta) {
        ta.value = text
        ta.select()
      }
    })

    term.attachCustomKeyEventHandler((ev) => {
      if (ev.type !== 'keydown') return true
      // Enter on a dead session reconnects it (nothing is listening for input anyway).
      const st = useWorkspace.getState().panes[paneId]?.status
      if (ev.key === 'Enter' && (st === 'closed' || st === 'error')) {
        useWorkspace.getState().reconnect(paneId)
        return false
      }
      if (isMac) return true
      const key = ev.key.toLowerCase()
      // Windows/Linux: Ctrl+C copies when text is selected (else it is ^C),
      // Ctrl+Shift+C always copies; Ctrl+(Shift+)V is left to the native
      // paste event so xterm does not also send ^V.
      if (ev.ctrlKey && !ev.altKey && key === 'c' && (ev.shiftKey || term.hasSelection())) {
        if (term.hasSelection()) window.api.clipboard.writeText(term.getSelection())
        return false
      }
      if (ev.ctrlKey && !ev.altKey && key === 'v') return false
      return true
    })

    term.onData((data) => {
      if (sessionRef.current) window.api.terminal.write(sessionRef.current, data)
    })

    const ro = new ResizeObserver(() => fit())
    ro.observe(el)
    void document.fonts.load('13px "JetBrains Mono"').then(() => fit())

    const unregister = registerPane(paneId, {
      getBuffer: () => {
        const b = term.buffer.active
        const lines: string[] = []
        for (let i = 0; i < b.length; i++) lines.push(b.getLine(i)?.translateToString(true) ?? '')
        return lines.join('\n').replace(/\n+$/, '\n')
      },
      focus: () => term.focus(),
      clear: () => term.clear(),
      write: (data) => {
        if (sessionRef.current) window.api.terminal.write(sessionRef.current, data)
      },
      findNext: (text, incremental) =>
        void search.findNext(text, { incremental, decorations: FIND_COLORS }),
      findPrevious: (text) => void search.findPrevious(text, { decorations: FIND_COLORS }),
      clearFind: () => search.clearDecorations(),
      selectAll: () => term.selectAll(),
      cols: () => term.cols,
      rows: () => term.rows
    })

    return () => {
      unregister()
      ro.disconnect()
      selSub.dispose()
      highlighterRef.current?.dispose()
      if (sessionRef.current) void window.api.terminal.close(sessionRef.current)
      sessionRef.current = null
      term.dispose()
      termRef.current = null
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [paneId])

  // ---- session lifecycle: one live session per connect attempt ---------------
  const attempt = pane?.attempt
  const started = pane?.started
  useEffect(() => {
    const term = termRef.current
    const current = useWorkspace.getState().panes[paneId]
    if (!term || !current || !current.started) return
    const sessionId = crypto.randomUUID()
    sessionRef.current = sessionId
    const store = useWorkspace.getState()
    store.setPaneSession(paneId, sessionId)
    store.setPaneStatus(paneId, 'connecting')
    if (current.attempt > 0) term.write(`\r\n\x1b[2m── reconnecting ──\x1b[0m\r\n`)

    const off = onSessionData(sessionId, (data) => term.write(data))
    window.api.terminal
      .open(sessionId, current.profile, term.cols, term.rows)
      .catch((err: Error) => {
        term.write(`\r\n\x1b[31m${err.message}\x1b[0m\r\n`)
        useWorkspace.getState().setPaneStatus(paneId, 'error', err.message)
      })

    return () => {
      off()
      void window.api.terminal.close(sessionId)
      if (sessionRef.current === sessionId) sessionRef.current = null
    }
  }, [paneId, attempt, started])

  // ---- settings and focus ----------------------------------------------------
  useEffect(() => {
    const term = termRef.current
    if (!term) return
    term.options.fontSize = fontSize
    fit()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [fontSize])

  useEffect(() => highlighterRef.current?.setEnabled(highlight), [highlight])

  useEffect(() => {
    visibleRef.current = visible
    if (visible) {
      fit()
      if (active && !useWorkspace.getState().ui.find) termRef.current?.focus()
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [visible, active, rect?.w, rect?.h])

  useEffect(() => {
    if (active && findOpen) findInputRef.current?.select()
    if (!findOpen) {
      searchRef.current?.clearDecorations()
      if (active) termRef.current?.focus()
    }
  }, [findOpen, active])

  if (!pane) return <></>

  const status = pane.status
  const overlay =
    status === 'idle' ? (
      <Overlay>
        <Plug className="h-4 w-4 text-muted-foreground" />
        <span>Not connected</span>
        <button
          className="rounded-sm border border-border bg-chrome px-2 py-0.5 text-foreground hover:bg-accent"
          onClick={() => reconnect(paneId)}
        >
          Connect
        </button>
      </Overlay>
    ) : status === 'closed' || status === 'error' ? (
      <Overlay corner>
        <span
          className={cn('dot', status === 'error' ? 'bg-destructive' : 'bg-muted-foreground')}
        />
        <span>{status === 'error' ? 'Connection failed' : 'Session closed'}</span>
        <button
          tabIndex={-1}
          className="rounded-sm border border-border bg-chrome px-2 py-0.5 text-foreground hover:bg-accent"
          onClick={() => reconnect(paneId)}
        >
          Reconnect <span className="kbd">Enter</span>
        </button>
      </Overlay>
    ) : null

  return (
    <div
      className={cn(
        'term-surface absolute flex flex-col overflow-hidden',
        active && showHeader && 'ring-1 ring-inset ring-primary/70'
      )}
      style={
        rect
          ? {
              left: `${rect.x * 100}%`,
              top: `${rect.y * 100}%`,
              width: `${rect.w * 100}%`,
              height: `${rect.h * 100}%`
            }
          : {
              visibility: 'hidden',
              pointerEvents: 'none',
              left: 0,
              top: 0,
              width: '100%',
              height: '100%'
            }
      }
      onMouseDown={() => focusPane(paneId)}
      onContextMenu={(e) => {
        const term = termRef.current
        showMenu(e, [
          {
            label: 'Copy',
            disabled: !term?.hasSelection(),
            onClick: () => term && window.api.clipboard.writeText(term.getSelection())
          },
          {
            label: 'Paste',
            onClick: () => void window.api.clipboard.readText().then((text) => term?.paste(text))
          },
          { label: 'Select all', onClick: () => term?.selectAll() },
          { separator: true },
          { label: 'Clear', onClick: () => term?.clear() },
          { label: 'Find…', onClick: () => setUi({ find: true }) },
          { separator: true },
          {
            label: 'Split right',
            onClick: () => useWorkspace.getState().splitPane(paneId, 'row', false, pane.profile)
          },
          {
            label: 'Split down',
            onClick: () => useWorkspace.getState().splitPane(paneId, 'col', false, pane.profile)
          },
          { label: 'Reconnect', onClick: () => reconnect(paneId) },
          { separator: true },
          { label: 'Close pane', danger: true, onClick: () => closePane(paneId) }
        ])
      }}
    >
      {showHeader && (
        <div
          className={cn(
            'flex h-5 shrink-0 items-center gap-1.5 border-b border-white/10 px-2 text-2xs',
            active ? 'bg-[#16191d] text-[#d3d7dc]' : 'bg-[#101214] text-[#7c848d]'
          )}
        >
          <StatusDot status={status} />
          <span className="truncate">{pane.profile.name}</span>
          <span
            className={cn('font-mono', pane.profile.type === 'sim' ? 'text-warning' : 'opacity-60')}
          >
            {TYPE_LABEL[pane.profile.type]}
          </span>
          <button
            className="ml-auto opacity-60 hover:opacity-100"
            title="Close pane"
            onClick={(e) => {
              e.stopPropagation()
              closePane(paneId)
            }}
          >
            <X className="h-3 w-3" />
          </button>
        </div>
      )}
      <div className="relative min-h-0 flex-1">
        <div ref={hostRef} className="absolute inset-0 pl-2 pt-1" />
        {status === 'connecting' && (
          <div className="pointer-events-none absolute right-2 top-1 flex items-center gap-1 text-2xs text-[#7c848d]">
            <Loader2 className="h-3 w-3" /> connecting
          </div>
        )}
        {overlay}
        {active && findOpen && (
          <div className="absolute right-3 top-2 z-10 flex items-center gap-1 rounded-sm border border-border bg-card p-1 shadow-lg shadow-black/40">
            <Input
              ref={findInputRef}
              autoFocus
              value={findText}
              placeholder="Find"
              className="h-6 w-44 text-xs"
              onChange={(e) => {
                setFindText(e.target.value)
                paneHandleFind(paneId, e.target.value)
              }}
              onKeyDown={(e) => {
                if (e.key === 'Escape') setUi({ find: false })
                else if (e.key === 'Enter') {
                  e.shiftKey
                    ? searchRef.current?.findPrevious(findText, { decorations: FIND_COLORS })
                    : searchRef.current?.findNext(findText, { decorations: FIND_COLORS })
                }
              }}
            />
            <button
              className="p-0.5 text-muted-foreground hover:text-foreground"
              title="Previous (Shift+Enter)"
              onClick={() =>
                searchRef.current?.findPrevious(findText, { decorations: FIND_COLORS })
              }
            >
              <ChevronUp className="h-3.5 w-3.5" />
            </button>
            <button
              className="p-0.5 text-muted-foreground hover:text-foreground"
              title="Next (Enter)"
              onClick={() => searchRef.current?.findNext(findText, { decorations: FIND_COLORS })}
            >
              <ChevronDown className="h-3.5 w-3.5" />
            </button>
            <button
              className="p-0.5 text-muted-foreground hover:text-foreground"
              title="Close (Esc)"
              onClick={() => setUi({ find: false })}
            >
              <X className="h-3.5 w-3.5" />
            </button>
          </div>
        )}
      </div>
    </div>
  )

  function paneHandleFind(id: string, text: string): void {
    if (!text) searchRef.current?.clearDecorations()
    else searchRef.current?.findNext(text, { incremental: true, decorations: FIND_COLORS })
    void id
  }
}

export function StatusDot({ status }: { status: string }): React.JSX.Element {
  return (
    <span
      className={cn(
        'dot',
        status === 'connected' && 'bg-success',
        status === 'connecting' && 'bg-warning',
        status === 'error' && 'bg-destructive',
        (status === 'closed' || status === 'idle') && 'bg-muted-foreground/50'
      )}
    />
  )
}

function Overlay({
  children,
  corner
}: {
  children: React.ReactNode
  corner?: boolean
}): React.JSX.Element {
  return (
    <div
      className={cn(
        'absolute z-10 flex items-center gap-2 text-xs text-[#9aa2ab]',
        corner
          ? 'bottom-2 right-3 rounded-sm border border-white/10 bg-[#16191d] px-2 py-1'
          : 'inset-0 justify-center bg-[#0b0c0d]'
      )}
    >
      {children}
    </div>
  )
}
