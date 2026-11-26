import { useEffect, useRef, useState } from 'react'
import { FlaskConical, Plus, Server, SquareTerminal, X } from 'lucide-react'
import { leaves } from '@renderer/lib/layout'
import { localProfile, useWorkspace } from '@renderer/store/workspace'
import { showMenu } from '@renderer/components/ContextMenu'
import { StatusDot } from '@renderer/components/PaneView'
import { DRAG_SESSION } from '@renderer/components/Sidebar'
import { cn } from '@renderer/lib/utils'
import { TAG_COLORS } from '../../../shared/types'

const DRAG_TAB = 'application/x-facterm-tab'

export default function TabBar(): React.JSX.Element {
  const tabs = useWorkspace((s) => s.tabs)
  const panes = useWorkspace((s) => s.panes)
  const activeTab = useWorkspace((s) => s.activeTab)
  const { selectTab, closeTab, moveTab, openProfile, duplicateActive, reconnect } =
    useWorkspace.getState()
  const [dropAt, setDropAt] = useState<number | null>(null)
  const stripRef = useRef<HTMLDivElement>(null)

  useEffect(() => {
    stripRef.current
      ?.querySelector<HTMLElement>(`[data-tab="${activeTab}"]`)
      ?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
  }, [activeTab, tabs.length])

  const insertionIndex = (e: React.DragEvent): number => {
    const els = [...(stripRef.current?.querySelectorAll<HTMLElement>('[data-tab]') ?? [])]
    for (let i = 0; i < els.length; i++) {
      const r = els[i].getBoundingClientRect()
      if (e.clientX < r.left + r.width / 2) return i
    }
    return els.length
  }

  return (
    <div className="flex h-8 shrink-0 items-stretch border-b border-border bg-chrome">
      <div
        ref={stripRef}
        role="tablist"
        className="flex min-w-0 items-stretch overflow-x-auto [scrollbar-width:none]"
        onWheel={(e) => {
          if (stripRef.current && Math.abs(e.deltaY) > Math.abs(e.deltaX))
            stripRef.current.scrollLeft += e.deltaY
        }}
        onDragOver={(e) => {
          if (
            e.dataTransfer.types.includes(DRAG_TAB) ||
            e.dataTransfer.types.includes(DRAG_SESSION)
          ) {
            e.preventDefault()
            setDropAt(insertionIndex(e))
          }
        }}
        onDragLeave={(e) => {
          if (!e.currentTarget.contains(e.relatedTarget as Node)) setDropAt(null)
        }}
        onDrop={(e) => {
          const at = insertionIndex(e)
          setDropAt(null)
          const tabFrom = e.dataTransfer.getData(DRAG_TAB)
          const sessionId = e.dataTransfer.getData(DRAG_SESSION)
          if (tabFrom) {
            const from = Number(tabFrom)
            moveTab(from, at > from ? at - 1 : at)
          } else if (sessionId) {
            const profile = useWorkspace.getState().profiles.find((p) => p.id === sessionId)
            if (profile) openProfile(profile, { index: at })
          }
        }}
      >
        {tabs.map((tab, i) => {
          const pane = panes[tab.active]
          if (!pane) return null
          const count = leaves(tab.root).length
          const isActive = tab.id === activeTab
          const Icon =
            pane.profile.type === 'sim'
              ? FlaskConical
              : pane.profile.type === 'local'
                ? SquareTerminal
                : Server
          const tag = pane.profile.color ? TAG_COLORS[pane.profile.color] : undefined
          return (
            <div
              key={tab.id}
              data-tab={tab.id}
              role="tab"
              aria-selected={isActive}
              draggable
              onDragStart={(e) => {
                e.dataTransfer.setData(DRAG_TAB, String(i))
                e.dataTransfer.effectAllowed = 'move'
              }}
              onDragEnd={() => setDropAt(null)}
              onMouseDown={(e) => {
                if (e.button === 1) {
                  e.preventDefault()
                  closeTab(tab.id)
                } else if (e.button === 0) selectTab(tab.id)
              }}
              onContextMenu={(e) => {
                selectTab(tab.id)
                showMenu(e, [
                  { label: 'Duplicate in new tab', onClick: () => duplicateActive() },
                  { label: 'Reconnect', onClick: () => reconnect(tab.active) },
                  { separator: true },
                  { label: 'Close tab', onClick: () => closeTab(tab.id) },
                  {
                    label: 'Close other tabs',
                    disabled: tabs.length < 2,
                    onClick: () =>
                      tabs.filter((t) => t.id !== tab.id).forEach((t) => closeTab(t.id))
                  },
                  {
                    label: 'Close tabs to the right',
                    disabled: i === tabs.length - 1,
                    onClick: () => tabs.slice(i + 1).forEach((t) => closeTab(t.id))
                  }
                ])
              }}
              title={`${pane.profile.name}${count > 1 ? ` (+${count - 1} split)` : ''}`}
              className={cn(
                'group relative flex min-w-[110px] max-w-[200px] shrink-0 items-center gap-1.5 border-r border-t-2 border-border px-2.5 text-sm',
                isActive
                  ? 'border-t-primary bg-background text-foreground'
                  : 'border-t-transparent text-muted-foreground hover:bg-accent/60'
              )}
            >
              {dropAt === i && <span className="absolute inset-y-0 -left-px w-0.5 bg-primary" />}
              {tag && (
                <span className="absolute inset-x-0 bottom-0 h-[2px]" style={{ background: tag }} />
              )}
              <StatusDot status={pane.status} />
              <Icon
                className={cn(
                  'h-3.5 w-3.5 shrink-0',
                  pane.profile.type === 'sim' && 'text-warning'
                )}
              />
              <span className="truncate">{pane.profile.name}</span>
              {pane.profile.type === 'sim' && (
                <span className="shrink-0 rounded-sm border border-warning/50 px-0.5 font-mono text-2xs leading-[12px] text-warning">
                  SIM
                </span>
              )}
              {count > 1 && (
                <span className="shrink-0 font-mono text-2xs text-muted-foreground">
                  +{count - 1}
                </span>
              )}
              <button
                aria-label="Close tab"
                className={cn(
                  'ml-auto shrink-0 rounded-sm p-0.5 hover:bg-accent hover:text-foreground',
                  isActive ? 'opacity-70' : 'opacity-0 group-hover:opacity-70'
                )}
                onMouseDown={(e) => e.stopPropagation()}
                onClick={() => closeTab(tab.id)}
              >
                <X className="h-3 w-3" />
              </button>
              {dropAt === tabs.length && i === tabs.length - 1 && (
                <span className="absolute inset-y-0 -right-px w-0.5 bg-primary" />
              )}
            </div>
          )
        })}
      </div>
      <button
        title="New local terminal"
        aria-label="New local terminal"
        onClick={() => openProfile(localProfile())}
        className="flex w-8 shrink-0 items-center justify-center text-muted-foreground hover:bg-accent hover:text-foreground"
      >
        <Plus className="h-3.5 w-3.5" />
      </button>
      <div className="min-w-4 flex-1" onDoubleClick={() => openProfile(localProfile())} />
    </div>
  )
}
