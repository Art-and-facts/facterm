import { useEffect, useMemo, useRef, useState } from 'react'
import { FlaskConical, Server, SquareTerminal, TerminalSquare, Zap } from 'lucide-react'
import { COMMANDS } from '../../../shared/commands'
import { leaves } from '@renderer/lib/layout'
import { localProfile, useWorkspace } from '@renderer/store/workspace'
import { runCommand } from '@renderer/lib/commands'
import { cn } from '@renderer/lib/utils'

interface Item {
  key: string
  group: 'Open tabs' | 'Saved sessions' | 'Commands'
  label: string
  detail?: string
  hint?: string
  icon: React.ReactNode
  run: (alt: boolean) => void
}

const isMac = window.api.platform === 'darwin'

/** Subsequence match; consecutive and word-start hits score higher. */
function score(text: string, query: string): number {
  if (!query) return 1
  const t = text.toLowerCase()
  const q = query.toLowerCase()
  const at = t.indexOf(q)
  if (at >= 0) return 100 - at + (at === 0 ? 20 : 0)
  let ti = 0
  let s = 0
  let streak = 0
  for (const ch of q) {
    const found = t.indexOf(ch, ti)
    if (found < 0) return 0
    streak = found === ti ? streak + 1 : 0
    s += 1 + streak + (found === 0 || /[\s\-_/.]/.test(t[found - 1]) ? 2 : 0)
    ti = found + 1
  }
  return s
}

export default function CommandPalette(): React.JSX.Element | null {
  const open = useWorkspace((s) => s.ui.palette)
  const profiles = useWorkspace((s) => s.profiles)
  const tabs = useWorkspace((s) => s.tabs)
  const panes = useWorkspace((s) => s.panes)
  const { setUi, selectTab, openProfile } = useWorkspace.getState()
  const [query, setQuery] = useState('')
  const [index, setIndex] = useState(0)
  const listRef = useRef<HTMLDivElement>(null)

  useEffect(() => {
    if (open) {
      setQuery('')
      setIndex(0)
    }
  }, [open])

  const items = useMemo<Item[]>(() => {
    const out: Item[] = []
    tabs.forEach((t, i) => {
      const p = panes[t.active]
      if (!p) return
      out.push({
        key: 'tab:' + t.id,
        group: 'Open tabs',
        label: p.profile.name,
        detail: `${i + 1} · ${p.status}${leaves(t.root).length > 1 ? ` · ${leaves(t.root).length} panes` : ''}`,
        icon: <TerminalSquare className="h-3.5 w-3.5" />,
        run: () => selectTab(t.id)
      })
    })
    for (const p of profiles) {
      out.push({
        key: 'session:' + p.id,
        group: 'Saved sessions',
        label: p.name,
        detail:
          p.type === 'sim'
            ? `SIM · ${p.folder || 'top level'}`
            : `${p.username ? p.username + '@' : ''}${p.host}${p.folder ? ' · ' + p.folder : ''}`,
        hint: 'Enter: new tab · Shift+Enter: split',
        icon:
          p.type === 'sim' ? (
            <FlaskConical className="h-3.5 w-3.5 text-warning" />
          ) : p.type === 'local' ? (
            <SquareTerminal className="h-3.5 w-3.5" />
          ) : (
            <Server className="h-3.5 w-3.5" />
          ),
        run: (alt) => openProfile(p, alt ? { split: 'row' } : undefined)
      })
    }
    out.push({
      key: 'local',
      group: 'Saved sessions',
      label: 'Local shell',
      detail: 'this computer',
      icon: <SquareTerminal className="h-3.5 w-3.5" />,
      run: () => openProfile(localProfile())
    })
    for (const c of COMMANDS) {
      if (c.id === 'palette.open') continue
      out.push({
        key: 'cmd:' + c.id,
        group: 'Commands',
        label: c.label,
        hint: isMac ? c.mac : c.other,
        icon: <Zap className="h-3.5 w-3.5" />,
        run: () => runCommand(c.id)
      })
    }
    return out
  }, [tabs, panes, profiles, selectTab, openProfile])

  const results = useMemo(() => {
    const scored = items
      .map((it) => ({
        it,
        s: Math.max(score(it.label, query), score(`${it.label} ${it.detail ?? ''}`, query) * 0.8)
      }))
      .filter((x) => x.s > 0)
    return query ? scored.sort((a, b) => b.s - a.s).map((x) => x.it) : scored.map((x) => x.it)
  }, [items, query])

  useEffect(() => setIndex(0), [query])
  useEffect(() => {
    listRef.current?.querySelector(`[data-i="${index}"]`)?.scrollIntoView({ block: 'nearest' })
  }, [index])

  if (!open) return null
  const close = (): void => setUi({ palette: false })
  const choose = (it: Item | undefined, alt: boolean): void => {
    if (!it) return
    close()
    // Let the palette unmount first so focus lands in the terminal, not here.
    setTimeout(() => it.run(alt), 0)
  }

  let lastGroup = ''
  return (
    <div
      className="fixed inset-0 z-[90] flex justify-center bg-black/40 pt-[10vh]"
      onMouseDown={close}
    >
      <div
        className="h-fit w-full max-w-xl overflow-hidden rounded-md border border-border bg-card shadow-2xl shadow-black/50"
        onMouseDown={(e) => e.stopPropagation()}
      >
        <input
          autoFocus
          value={query}
          spellCheck={false}
          placeholder="Go to session, switch tab, run command…"
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Escape') close()
            else if (e.key === 'ArrowDown')
              (e.preventDefault(), setIndex((i) => Math.min(results.length - 1, i + 1)))
            else if (e.key === 'ArrowUp') (e.preventDefault(), setIndex((i) => Math.max(0, i - 1)))
            else if (e.key === 'Enter') choose(results[index], e.shiftKey)
          }}
          className="h-9 w-full border-b border-border bg-transparent px-3 text-base outline-none placeholder:text-muted-foreground/70"
        />
        <div ref={listRef} className="max-h-[50vh] overflow-y-auto py-1">
          {results.length === 0 && (
            <div className="px-3 py-3 text-xs text-muted-foreground">
              Nothing matches “{query}”.
            </div>
          )}
          {results.map((it, i) => {
            const header = !query && it.group !== lastGroup
            lastGroup = it.group
            return (
              <div key={it.key}>
                {header && (
                  <div className="px-3 pb-0.5 pt-1.5 text-2xs font-medium uppercase tracking-wider text-muted-foreground">
                    {it.group}
                  </div>
                )}
                <div
                  data-i={i}
                  onMouseMove={() => setIndex(i)}
                  onClick={(e) => choose(it, e.shiftKey)}
                  className={cn(
                    'flex h-[26px] items-center gap-2 px-3 text-sm',
                    i === index && 'bg-primary/25'
                  )}
                >
                  <span className="text-muted-foreground">{it.icon}</span>
                  <span className="truncate">{it.label}</span>
                  {it.detail && (
                    <span className="truncate font-mono text-2xs text-muted-foreground">
                      {it.detail}
                    </span>
                  )}
                  {it.hint && (
                    <span className="ml-auto shrink-0 font-mono text-2xs text-muted-foreground">
                      {it.hint}
                    </span>
                  )}
                </div>
              </div>
            )
          })}
        </div>
      </div>
    </div>
  )
}
