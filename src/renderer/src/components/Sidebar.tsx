import { useEffect, useMemo, useRef, useState } from 'react'
import {
  ChevronDown,
  ChevronRight,
  FlaskConical,
  Folder,
  FolderOpen,
  FolderPlus,
  Plus,
  Search,
  Server,
  SquareTerminal,
  X
} from 'lucide-react'
import { useWorkspace } from '@renderer/store/workspace'
import { showMenu } from '@renderer/components/ContextMenu'
import { confirmDialog, promptDialog } from '@renderer/lib/dialogs'
import { cn } from '@renderer/lib/utils'
import { TAG_COLORS, type SessionProfile } from '../../../shared/types'

interface FolderNode {
  path: string
  name: string
  folders: FolderNode[]
  sessions: SessionProfile[]
}

type Row =
  | { kind: 'folder'; node: FolderNode; depth: number }
  | { kind: 'session'; profile: SessionProfile; depth: number }

export const DRAG_SESSION = 'application/x-facterm-session'
const EXPANDED_KEY = 'facterm.expanded.v1'

function matches(p: SessionProfile, q: string): boolean {
  const hay =
    `${p.name} ${p.host} ${p.username} ${p.folder} ${p.type === 'sim' ? 'sim simulated' : p.type}`.toLowerCase()
  return q.split(/\s+/).every((word) => hay.includes(word))
}

function buildTree(profiles: SessionProfile[], folders: string[], query: string): FolderNode {
  const root: FolderNode = { path: '', name: '', folders: [], sessions: [] }
  const index = new Map<string, FolderNode>([['', root]])
  const ensure = (path: string): FolderNode => {
    const hit = index.get(path)
    if (hit) return hit
    const parts = path.split('/')
    const parent = ensure(parts.slice(0, -1).join('/'))
    const node: FolderNode = { path, name: parts[parts.length - 1], folders: [], sessions: [] }
    parent.folders.push(node)
    index.set(path, node)
    return node
  }
  folders.forEach(ensure)
  for (const p of profiles) if (!query || matches(p, query)) ensure(p.folder).sessions.push(p)
  const sort = (n: FolderNode): void => {
    n.folders.sort((a, b) => a.name.localeCompare(b.name))
    n.sessions.sort((a, b) => a.name.localeCompare(b.name, undefined, { numeric: true }))
    n.folders.forEach(sort)
  }
  sort(root)
  return root
}

const countSessions = (n: FolderNode): number =>
  n.sessions.length + n.folders.reduce((sum, f) => sum + countSessions(f), 0)

function loadExpanded(): Set<string> | null {
  try {
    const raw = localStorage.getItem(EXPANDED_KEY)
    return raw ? new Set(JSON.parse(raw) as string[]) : null
  } catch {
    return null
  }
}

export default function Sidebar(): React.JSX.Element {
  const profiles = useWorkspace((s) => s.profiles)
  const folders = useWorkspace((s) => s.folders)
  const panes = useWorkspace((s) => s.panes)
  const activeProfileId = useWorkspace((s) => {
    const tab = s.tabs.find((t) => t.id === s.activeTab)
    return tab ? s.panes[tab.active]?.profile.id : undefined
  })
  const {
    openProfile,
    setUi,
    deleteProfiles,
    moveProfile,
    createFolder,
    renameFolder,
    deleteFolder,
    saveProfile
  } = useWorkspace.getState()

  const [query, setQuery] = useState('')
  const [expanded, setExpanded] = useState<Set<string>>(() => loadExpanded() ?? new Set(folders))
  const [selected, setSelected] = useState<string | null>(null)
  const [dropTarget, setDropTarget] = useState<string | null>(null)
  const listRef = useRef<HTMLDivElement>(null)
  const searchRef = useRef<HTMLInputElement>(null)

  // First run: expand everything the library came with.
  const seeded = useRef(loadExpanded() !== null)
  useEffect(() => {
    if (!seeded.current && folders.length) {
      seeded.current = true
      setExpanded(new Set(folders))
    }
  }, [folders])
  useEffect(() => {
    localStorage.setItem(EXPANDED_KEY, JSON.stringify([...expanded]))
  }, [expanded])

  const q = query.trim().toLowerCase()
  const tree = useMemo(() => buildTree(profiles, folders, q), [profiles, folders, q])

  // Connection state per saved session: best status across its open panes.
  const state = useMemo(() => {
    const rank = { connected: 3, connecting: 2, error: 1, closed: 0, idle: 0 } as const
    const map = new Map<string, keyof typeof rank>()
    for (const p of Object.values(panes)) {
      const cur = map.get(p.profile.id)
      if (cur === undefined || rank[p.status] > rank[cur]) map.set(p.profile.id, p.status)
    }
    return map
  }, [panes])

  const rows = useMemo(() => {
    const out: Row[] = []
    const walk = (n: FolderNode, depth: number): void => {
      for (const f of n.folders) {
        if (q && countSessions(f) === 0) continue
        out.push({ kind: 'folder', node: f, depth })
        if (q || expanded.has(f.path)) walk(f, depth + 1)
      }
      for (const s of n.sessions) out.push({ kind: 'session', profile: s, depth })
    }
    walk(tree, 0)
    return out
  }, [tree, expanded, q])

  const rowKey = (r: Row): string =>
    r.kind === 'folder' ? 'f:' + r.node.path : 's:' + r.profile.id
  const toggle = (path: string): void =>
    setExpanded((prev) => {
      const next = new Set(prev)
      if (!next.delete(path)) next.add(path)
      return next
    })

  const newSession = (folder = ''): void =>
    setUi({ sessionDialog: { profile: null, draft: { folder } } })

  const newFolder = async (parent = ''): Promise<void> => {
    const name = await promptDialog({
      title: 'New folder',
      label: parent ? `Inside “${parent}”` : 'Folder name'
    })
    if (!name) return
    const path = [parent, name.replace(/\//g, '-')].filter(Boolean).join('/')
    createFolder(path)
    setExpanded((p) => new Set([...p, parent, path].filter(Boolean)))
  }

  const sessionMenu = (e: React.MouseEvent, p: SessionProfile): void =>
    showMenu(e, [
      { label: 'Connect', onClick: () => openProfile(p) },
      { label: 'Open in split right', onClick: () => openProfile(p, { split: 'row' }) },
      { label: 'Open in split down', onClick: () => openProfile(p, { split: 'col' }) },
      { separator: true },
      { label: 'Edit…', onClick: () => setUi({ sessionDialog: { profile: p } }) },
      {
        label: 'Duplicate',
        onClick: () => saveProfile({ ...p, id: crypto.randomUUID(), name: p.name + ' copy' })
      },
      { separator: true },
      {
        label: 'Delete…',
        danger: true,
        onClick: async () => {
          if (
            await confirmDialog({
              title: `Delete “${p.name}”?`,
              message: 'The saved session is removed. Open tabs stay open.',
              confirmLabel: 'Delete',
              danger: true
            })
          )
            deleteProfiles([p.id])
        }
      }
    ])

  const folderMenu = (e: React.MouseEvent, f: FolderNode): void =>
    showMenu(e, [
      { label: 'New session here…', onClick: () => newSession(f.path) },
      { label: 'New subfolder…', onClick: () => newFolder(f.path) },
      {
        label: 'Rename…',
        onClick: async () => {
          const name = await promptDialog({
            title: 'Rename folder',
            label: 'Name',
            initial: f.name
          })
          if (name)
            renameFolder(
              f.path,
              [...f.path.split('/').slice(0, -1), name.replace(/\//g, '-')].join('/')
            )
        }
      },
      { separator: true },
      {
        label: 'Delete folder…',
        danger: true,
        onClick: async () => {
          if (
            await confirmDialog({
              title: `Delete folder “${f.name}”?`,
              message: 'Sessions inside are kept and moved up one level.',
              confirmLabel: 'Delete folder',
              danger: true
            })
          )
            deleteFolder(f.path)
        }
      }
    ])

  const activate = (r: Row, alt = false): void => {
    if (r.kind === 'folder') return toggle(r.node.path)
    openProfile(r.profile, alt ? { split: 'row' } : undefined)
  }

  const onKeyDown = (e: React.KeyboardEvent): void => {
    const i = rows.findIndex((r) => rowKey(r) === selected)
    const cur = rows[i]
    const move = (to: number): void => {
      const row = rows[Math.max(0, Math.min(rows.length - 1, to))]
      if (row) {
        setSelected(rowKey(row))
        listRef.current
          ?.querySelector(`[data-key="${CSS.escape(rowKey(row))}"]`)
          ?.scrollIntoView({ block: 'nearest' })
      }
    }
    switch (e.key) {
      case 'ArrowDown':
        e.preventDefault()
        return move(i + 1)
      case 'ArrowUp':
        e.preventDefault()
        return i <= 0 && !query ? move(0) : move(i - 1)
      case 'Home':
        return move(0)
      case 'End':
        return move(rows.length - 1)
      case 'ArrowRight':
        if (cur?.kind === 'folder' && !expanded.has(cur.node.path)) toggle(cur.node.path)
        else move(i + 1)
        return e.preventDefault()
      case 'ArrowLeft':
        if (cur?.kind === 'folder' && expanded.has(cur.node.path)) toggle(cur.node.path)
        else if (cur) {
          const parent = cur.kind === 'folder' ? cur.node.path : cur.profile.folder
          const up = parent
            .split('/')
            .slice(0, cur.kind === 'folder' ? -1 : undefined)
            .join('/')
          const idx = rows.findIndex(
            (r) => r.kind === 'folder' && r.node.path === (cur.kind === 'folder' ? up : parent)
          )
          if (idx >= 0) move(idx)
        }
        return e.preventDefault()
      case 'Enter':
        if (cur) activate(cur, e.altKey || e.shiftKey)
        return e.preventDefault()
      case 'F2':
        if (cur?.kind === 'session') setUi({ sessionDialog: { profile: cur.profile } })
        return
      case 'Delete':
      case 'Backspace':
        if (cur?.kind === 'session') {
          const p = cur.profile
          void confirmDialog({
            title: `Delete “${p.name}”?`,
            confirmLabel: 'Delete',
            danger: true
          }).then((ok) => ok && deleteProfiles([p.id]))
        }
        return
      case '/':
        e.preventDefault()
        return searchRef.current?.focus()
    }
  }

  const openCount = [...state.values()].filter(
    (s) => s === 'connected' || s === 'connecting'
  ).length

  return (
    <aside className="flex h-full min-w-0 flex-col bg-sidebar" aria-label="Saved sessions">
      <div className="flex h-8 shrink-0 items-center gap-1 border-b border-border px-2">
        <span className="text-2xs font-medium uppercase tracking-wider text-muted-foreground">
          Sessions
        </span>
        <span className="ml-auto" />
        <IconBtn title="New folder" onClick={() => newFolder()}>
          <FolderPlus className="h-3.5 w-3.5" />
        </IconBtn>
        <IconBtn title="New session…" onClick={() => newSession()}>
          <Plus className="h-3.5 w-3.5" />
        </IconBtn>
      </div>

      <div className="relative shrink-0 border-b border-border p-1.5">
        <Search className="pointer-events-none absolute left-3 top-1/2 h-3 w-3 -translate-y-1/2 text-muted-foreground" />
        <input
          ref={searchRef}
          id="session-search"
          value={query}
          placeholder="Filter sessions"
          spellCheck={false}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Escape') setQuery('')
            if (e.key === 'ArrowDown' || e.key === 'Enter') {
              e.preventDefault()
              listRef.current?.focus()
              if (rows[0]) setSelected(rowKey(rows[0]))
              if (e.key === 'Enter' && rows.filter((r) => r.kind === 'session').length === 1) {
                const only = rows.find((r) => r.kind === 'session')
                if (only) activate(only)
              }
            }
          }}
          className="h-6 w-full rounded-sm border border-border bg-background pl-6 pr-6 text-xs outline-none placeholder:text-muted-foreground/70 focus:border-primary"
        />
        {query && (
          <button
            className="absolute right-3 top-1/2 -translate-y-1/2 text-muted-foreground hover:text-foreground"
            onClick={() => setQuery('')}
          >
            <X className="h-3 w-3" />
          </button>
        )}
      </div>

      <div
        ref={listRef}
        tabIndex={0}
        role="tree"
        onKeyDown={onKeyDown}
        className="min-h-0 flex-1 overflow-y-auto py-1 outline-none"
        onDragOver={(e) => {
          if (e.dataTransfer.types.includes(DRAG_SESSION)) {
            e.preventDefault()
            setDropTarget('')
          }
        }}
        onDragLeave={() => setDropTarget(null)}
        onDrop={(e) => {
          const id = e.dataTransfer.getData(DRAG_SESSION)
          setDropTarget(null)
          if (id) moveProfile(id, '')
        }}
        onContextMenu={(e) =>
          showMenu(e, [
            { label: 'New session…', onClick: () => newSession() },
            { label: 'New folder…', onClick: () => newFolder() }
          ])
        }
      >
        {rows.length === 0 && (
          <p className="px-3 py-4 text-xs leading-relaxed text-muted-foreground">
            {q
              ? 'No sessions match.'
              : 'No saved sessions yet. Use + to add an SSH host, a local shell, or a simulated device.'}
          </p>
        )}
        {rows.map((r) => {
          const key = rowKey(r)
          const isSel = selected === key
          const pad = 8 + r.depth * 14
          if (r.kind === 'folder') {
            const open = q || expanded.has(r.node.path)
            return (
              <div
                key={key}
                data-key={key}
                role="treeitem"
                aria-expanded={!!open}
                onClick={() => (setSelected(key), toggle(r.node.path))}
                onContextMenu={(e) => (setSelected(key), folderMenu(e, r.node))}
                onDragOver={(e) => {
                  if (e.dataTransfer.types.includes(DRAG_SESSION)) {
                    e.preventDefault()
                    e.stopPropagation()
                    setDropTarget(r.node.path)
                  }
                }}
                onDrop={(e) => {
                  e.stopPropagation()
                  const id = e.dataTransfer.getData(DRAG_SESSION)
                  setDropTarget(null)
                  if (id) {
                    moveProfile(id, r.node.path)
                    setExpanded((p) => new Set([...p, r.node.path]))
                  }
                }}
                style={{ paddingLeft: pad }}
                className={cn(
                  'flex h-[22px] items-center gap-1 pr-2 text-sm text-foreground',
                  isSel ? 'bg-primary/20' : 'hover:bg-accent/60',
                  dropTarget === r.node.path &&
                    'bg-primary/25 outline outline-1 -outline-offset-1 outline-primary'
                )}
              >
                {open ? (
                  <ChevronDown className="h-3 w-3 shrink-0 text-muted-foreground" />
                ) : (
                  <ChevronRight className="h-3 w-3 shrink-0 text-muted-foreground" />
                )}
                {open ? (
                  <FolderOpen className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
                ) : (
                  <Folder className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
                )}
                <span className="truncate">{r.node.name}</span>
                <span className="ml-auto font-mono text-2xs text-muted-foreground">
                  {countSessions(r.node)}
                </span>
              </div>
            )
          }
          const p = r.profile
          const st = state.get(p.id)
          const isActive = activeProfileId === p.id && (st === 'connected' || st === 'connecting')
          const Icon =
            p.type === 'sim' ? FlaskConical : p.type === 'local' ? SquareTerminal : Server
          return (
            <div
              key={key}
              data-key={key}
              role="treeitem"
              draggable
              onDragStart={(e) => {
                e.dataTransfer.setData(DRAG_SESSION, p.id)
                e.dataTransfer.effectAllowed = 'copyMove'
              }}
              onClick={() => setSelected(key)}
              onDoubleClick={() => openProfile(p)}
              onContextMenu={(e) => (setSelected(key), sessionMenu(e, p))}
              title={`${p.name}\n${p.type === 'sim' ? 'SIMULATED device (no network)' : p.type === 'local' ? 'Local shell' : `${p.username}@${p.host}:${p.port}`}`}
              style={{ paddingLeft: pad + 12 }}
              className={cn(
                'relative flex h-[22px] items-center gap-1.5 pr-2 text-sm',
                isSel || isActive ? 'bg-primary/20' : 'hover:bg-accent/60'
              )}
            >
              {isActive && <span className="absolute inset-y-0 left-0 w-[2px] bg-primary" />}
              {p.color && (
                <span
                  className="absolute inset-y-1 left-[3px] w-[3px]"
                  style={{ background: TAG_COLORS[p.color] }}
                />
              )}
              <span
                className={cn(
                  'dot',
                  st === 'connected' && 'bg-success',
                  st === 'connecting' && 'bg-warning',
                  st === 'error' && 'bg-destructive',
                  (!st || st === 'closed' || st === 'idle') && 'border border-muted-foreground/40'
                )}
              />
              <Icon
                className={cn(
                  'h-3.5 w-3.5 shrink-0',
                  p.type === 'sim' ? 'text-warning' : 'text-muted-foreground'
                )}
              />
              <span className="truncate">{p.name}</span>
              {p.type === 'sim' ? (
                <span className="ml-auto shrink-0 rounded-sm border border-warning/50 px-1 font-mono text-2xs leading-[13px] text-warning">
                  SIM
                </span>
              ) : (
                <span className="ml-auto shrink-0 truncate pl-2 font-mono text-2xs text-muted-foreground">
                  {p.type === 'local' ? 'local' : p.host}
                </span>
              )}
            </div>
          )
        })}
        {dropTarget === '' && (
          <div className="mx-2 mt-1 border border-dashed border-primary/60 px-2 py-1 text-2xs text-muted-foreground">
            Move to top level
          </div>
        )}
      </div>

      <div className="flex h-6 shrink-0 items-center justify-between border-t border-border px-2 font-mono text-2xs text-muted-foreground">
        <span>{profiles.length} saved</span>
        <span>{openCount} open</span>
      </div>
    </aside>
  )
}

function IconBtn({
  title,
  onClick,
  children
}: {
  title: string
  onClick: () => void
  children: React.ReactNode
}): React.JSX.Element {
  return (
    <button
      title={title}
      aria-label={title}
      onClick={onClick}
      className="flex h-6 w-6 items-center justify-center rounded-sm text-muted-foreground hover:bg-accent hover:text-foreground"
    >
      {children}
    </button>
  )
}
