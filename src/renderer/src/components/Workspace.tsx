import { useMemo, useRef, useState } from 'react'
import { FlaskConical, FolderPlus, SquareTerminal } from 'lucide-react'
import { computeLayout, leaves, type Rect } from '@renderer/lib/layout'
import { localProfile, useWorkspace } from '@renderer/store/workspace'
import PaneView from '@renderer/components/PaneView'
import Explorer from '@renderer/components/Explorer'
import { DRAG_SESSION } from '@renderer/components/Sidebar'
import { cn } from '@renderer/lib/utils'
import logo from '@renderer/assets/facterm-icon.png'

type Zone = 'left' | 'right' | 'top' | 'bottom' | 'center'

const FULL: Rect = { x: 0, y: 0, w: 1, h: 1 }
const mod = window.api.platform === 'darwin' ? '⌘' : 'Ctrl+Shift+'

export default function Workspace(): React.JSX.Element {
  const tabs = useWorkspace((s) => s.tabs)
  const panes = useWorkspace((s) => s.panes)
  const activeTabId = useWorkspace((s) => s.activeTab)
  const explorerW = useWorkspace((s) => s.ui.explorerW)
  const { setSplitRatio, setUi, openProfile, splitPane } = useWorkspace.getState()
  const areaRef = useRef<HTMLDivElement>(null)
  const [drop, setDrop] = useState<{ pane: string; zone: Zone } | null>(null)

  const tab = tabs.find((t) => t.id === activeTabId)
  const layout = useMemo(() => (tab ? computeLayout(tab.root) : null), [tab])
  const activePane = tab ? panes[tab.active] : undefined
  const paneCount = tab ? leaves(tab.root).length : 0
  const explorerOn =
    !!tab?.explorer &&
    !!activePane &&
    (activePane.profile.type !== 'sim' || activePane.profile.flavor !== 'cisco')

  // Rect of every on-screen pane: the zoomed pane fills the area, others hide.
  const rectOf = (paneId: string): Rect | null => {
    if (!tab || !layout) return null
    if (tab.zoom) return tab.zoom === paneId ? FULL : null
    return layout.rects[paneId] ?? null
  }

  const startDividerDrag = (
    e: React.PointerEvent,
    id: string,
    dir: 'row' | 'col',
    region: Rect
  ): void => {
    e.preventDefault()
    const el = e.currentTarget as HTMLElement
    el.setPointerCapture(e.pointerId)
    const box = areaRef.current!.getBoundingClientRect()
    const move = (ev: PointerEvent): void => {
      const abs =
        dir === 'row' ? (ev.clientX - box.left) / box.width : (ev.clientY - box.top) / box.height
      const origin = dir === 'row' ? region.x : region.y
      const size = dir === 'row' ? region.w : region.h
      setSplitRatio(tab!.id, id, (abs - origin) / size)
    }
    const up = (): void => {
      el.removeEventListener('pointermove', move)
      el.removeEventListener('pointerup', up)
    }
    el.addEventListener('pointermove', move)
    el.addEventListener('pointerup', up)
  }

  const startExplorerDrag = (e: React.PointerEvent): void => {
    e.preventDefault()
    const el = e.currentTarget as HTMLElement
    el.setPointerCapture(e.pointerId)
    const left = el.parentElement!.getBoundingClientRect().left
    const move = (ev: PointerEvent): void =>
      setUi({ explorerW: Math.max(200, Math.min(640, ev.clientX - left)) })
    const up = (): void => {
      el.removeEventListener('pointermove', move)
      el.removeEventListener('pointerup', up)
    }
    el.addEventListener('pointermove', move)
    el.addEventListener('pointerup', up)
  }

  const zoneAt = (e: React.DragEvent): { pane: string; zone: Zone } | null => {
    if (!tab || !layout || tab.zoom) return null
    const box = areaRef.current!.getBoundingClientRect()
    const x = (e.clientX - box.left) / box.width
    const y = (e.clientY - box.top) / box.height
    for (const [id, r] of Object.entries(layout.rects)) {
      if (x < r.x || x > r.x + r.w || y < r.y || y > r.y + r.h) continue
      const fx = (x - r.x) / r.w
      const fy = (y - r.y) / r.h
      const zone: Zone =
        fx < 0.25
          ? 'left'
          : fx > 0.75
            ? 'right'
            : fy < 0.25
              ? 'top'
              : fy > 0.75
                ? 'bottom'
                : 'center'
      return { pane: id, zone }
    }
    return null
  }

  const onDrop = (e: React.DragEvent): void => {
    e.preventDefault()
    const target = zoneAt(e)
    setDrop(null)
    const profile = useWorkspace
      .getState()
      .profiles.find((p) => p.id === e.dataTransfer.getData(DRAG_SESSION))
    if (!profile) return
    if (!target || target.zone === 'center') return openProfile(profile)
    const dir = target.zone === 'left' || target.zone === 'right' ? 'row' : 'col'
    splitPane(target.pane, dir, target.zone === 'left' || target.zone === 'top', profile)
  }

  return (
    <div className="flex min-h-0 flex-1">
      {explorerOn && activePane && (
        <>
          <div className="shrink-0" style={{ width: explorerW }}>
            <Explorer key={activePane.sessionId ?? activePane.id} pane={activePane} />
          </div>
          <div
            className="w-[5px] shrink-0 cursor-col-resize border-x border-border bg-sidebar hover:bg-primary/40"
            onPointerDown={startExplorerDrag}
            title="Drag to resize"
          />
        </>
      )}

      <div
        ref={areaRef}
        className="term-surface relative min-w-0 flex-1 overflow-hidden"
        onDragOver={(e) => {
          if (!e.dataTransfer.types.includes(DRAG_SESSION)) return
          e.preventDefault()
          setDrop(zoneAt(e))
        }}
        onDragLeave={(e) => {
          if (!e.currentTarget.contains(e.relatedTarget as Node)) setDrop(null)
        }}
        onDrop={onDrop}
      >
        {/* Every pane of every tab stays mounted so sessions survive tab switches and re-layouts. */}
        {Object.keys(panes).map((id) => (
          <PaneView
            key={id}
            paneId={id}
            rect={rectOf(id)}
            active={!!tab && tab.active === id}
            showHeader={paneCount > 1 && !tab?.zoom}
          />
        ))}

        {tab &&
          layout &&
          !tab.zoom &&
          layout.dividers.map((d) => {
            const row = d.dir === 'row'
            const pos = row ? d.region.x + d.region.w * d.ratio : d.region.y + d.region.h * d.ratio
            return (
              <div
                key={d.id}
                onPointerDown={(e) => startDividerDrag(e, d.id, d.dir, d.region)}
                onDoubleClick={() => setSplitRatio(tab.id, d.id, 0.5)}
                title="Drag to resize · double-click to even out"
                className={cn(
                  'group absolute z-20 flex items-center justify-center',
                  row ? 'cursor-col-resize' : 'cursor-row-resize'
                )}
                style={
                  row
                    ? {
                        left: `calc(${pos * 100}% - 3px)`,
                        width: 6,
                        top: `${d.region.y * 100}%`,
                        height: `${d.region.h * 100}%`
                      }
                    : {
                        top: `calc(${pos * 100}% - 3px)`,
                        height: 6,
                        left: `${d.region.x * 100}%`,
                        width: `${d.region.w * 100}%`
                      }
                }
              >
                <span
                  className={cn(
                    'bg-white/10 group-hover:bg-primary',
                    row ? 'h-full w-px' : 'h-px w-full'
                  )}
                />
              </div>
            )
          })}

        {drop && layout && (
          <div
            className="pointer-events-none absolute z-30 border border-primary bg-primary/25"
            style={dropStyle(layout.rects[drop.pane], drop.zone)}
          />
        )}

        {!tab && <Welcome onDrop={onDrop} />}
      </div>
    </div>
  )
}

function dropStyle(r: Rect, zone: Zone): React.CSSProperties {
  const half = (v: number): number => v / 2
  const box =
    zone === 'left'
      ? { ...r, w: half(r.w) }
      : zone === 'right'
        ? { ...r, x: r.x + half(r.w), w: half(r.w) }
        : zone === 'top'
          ? { ...r, h: half(r.h) }
          : zone === 'bottom'
            ? { ...r, y: r.y + half(r.h), h: half(r.h) }
            : r
  return {
    left: `${box.x * 100}%`,
    top: `${box.y * 100}%`,
    width: `${box.w * 100}%`,
    height: `${box.h * 100}%`
  }
}

function Welcome({ onDrop }: { onDrop: (e: React.DragEvent) => void }): React.JSX.Element {
  const profiles = useWorkspace((s) => s.profiles)
  const { openProfile, setUi } = useWorkspace.getState()
  const sim = profiles.find((p) => p.type === 'sim' && p.flavor !== 'cisco')
  const rows: [string, string][] = [
    [`${mod}${mod === '⌘' ? 'P' : 'P'}`, 'Go to session or command'],
    [`${mod}${mod === '⌘' ? 'N' : 'N'}`, 'New session'],
    [`${mod}${mod === '⌘' ? 'T' : 'T'}`, 'New local terminal'],
    [`${mod}${mod === '⌘' ? 'D' : 'D'}`, 'Split right'],
    [`${mod}${mod === '⌘' ? 'B' : 'B'}`, 'Toggle sidebar']
  ]
  return (
    <div
      className="absolute inset-0 z-10 flex items-center justify-center bg-background"
      onDragOver={(e) => e.preventDefault()}
      onDrop={onDrop}
    >
      <div className="w-[360px] text-sm">
        <div className="mb-4 flex items-center gap-2">
          <img src={logo} alt="" className="h-6 w-6" />
          <span className="font-mono text-lg font-bold">facterm</span>
        </div>
        <div className="mb-4 flex flex-wrap gap-2">
          <Action
            icon={<SquareTerminal className="h-3.5 w-3.5" />}
            label="Local terminal"
            onClick={() => openProfile(localProfile())}
          />
          <Action
            icon={<FolderPlus className="h-3.5 w-3.5" />}
            label="New session…"
            onClick={() => setUi({ sessionDialog: { profile: null } })}
          />
          {sim && (
            <Action
              icon={<FlaskConical className="h-3.5 w-3.5 text-warning" />}
              label={`Try simulated ${sim.name}`}
              onClick={() => openProfile(sim)}
            />
          )}
        </div>
        <table className="w-full text-xs text-muted-foreground">
          <tbody>
            {rows.map(([k, label]) => (
              <tr key={k} className="border-t border-border">
                <td className="py-1.5">
                  <span className="kbd">{k}</span>
                </td>
                <td className="py-1.5 text-right">{label}</td>
              </tr>
            ))}
          </tbody>
        </table>
        <p className="mt-4 text-xs text-muted-foreground">
          Drag a session here to open it. Sessions marked{' '}
          <span className="font-mono text-warning">SIM</span> are simulated: nothing leaves this
          computer. SSH sessions are real.
        </p>
      </div>
    </div>
  )
}

function Action({
  icon,
  label,
  onClick
}: {
  icon: React.ReactNode
  label: string
  onClick: () => void
}): React.JSX.Element {
  return (
    <button
      onClick={onClick}
      className="flex h-7 items-center gap-1.5 rounded-sm border border-border bg-chrome px-2.5 text-xs hover:bg-accent"
    >
      {icon}
      {label}
    </button>
  )
}
