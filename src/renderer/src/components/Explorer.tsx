import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import {
  AlertTriangle,
  ArrowDown,
  ArrowUp,
  Download,
  Eye,
  EyeOff,
  File as FileIcon,
  Folder,
  FolderPlus,
  Home,
  Link2,
  RefreshCw,
  SquareTerminal,
  Trash2,
  Upload,
  X
} from 'lucide-react'
import { useWorkspace, type Pane } from '@renderer/store/workspace'
import { showMenu } from '@renderer/components/ContextMenu'
import { confirmDialog } from '@renderer/lib/dialogs'
import { paneHandle } from '@renderer/lib/paneRegistry'
import { joinPath, parentPath, formatSize, baseName } from '../../../shared/paths'
import { cn } from '@renderer/lib/utils'
import type { FileEntry, FsInfo } from '../../../shared/types'

/** Remember each session's folder so switching panes/tabs lands where you left off. */
const cwdCache = new Map<string, string>()

type SortKey = 'name' | 'size' | 'mtime'

function fmtTime(ms: number): string {
  const d = new Date(ms)
  const p = (n: number): string => String(n).padStart(2, '0')
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`
}

export default function Explorer({ pane }: { pane: Pane }): React.JSX.Element {
  const sessionId = pane.sessionId
  const connected = pane.status === 'connected'
  const transfers = useWorkspace((s) => s.transfers)
  const clearTransfers = useWorkspace((s) => s.clearTransfers)

  const [info, setInfo] = useState<FsInfo | null | 'none'>(null)
  const [path, setPath] = useState('')
  const [pathText, setPathText] = useState('')
  const [entries, setEntries] = useState<FileEntry[]>([])
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [selected, setSelected] = useState<Set<string>>(new Set())
  const [anchor, setAnchor] = useState<string | null>(null)
  const [sort, setSort] = useState<{ key: SortKey; dir: 1 | -1 }>({ key: 'name', dir: 1 })
  const [showHidden, setShowHidden] = useState(true)
  const [renaming, setRenaming] = useState<string | null>(null)
  const [creating, setCreating] = useState(false)
  const [dragOver, setDragOver] = useState<string | null>(null)
  const [width, setWidth] = useState(300)
  const rootRef = useRef<HTMLDivElement>(null)
  const listRef = useRef<HTMLDivElement>(null)
  const seenDone = useRef(new Set<string>())

  useEffect(() => {
    const ro = new ResizeObserver(([e]) => setWidth(e.contentRect.width))
    if (rootRef.current) ro.observe(rootRef.current)
    return () => ro.disconnect()
  }, [])

  const sep = info && info !== 'none' ? info.sep : '/'

  const load = useCallback(
    async (target: string, keepSelection = false): Promise<void> => {
      if (!sessionId) return
      setLoading(true)
      try {
        const list = await window.api.fs.list(sessionId, target)
        setEntries(list)
        setPath(target)
        setPathText(target)
        setError(null)
        cwdCache.set(sessionId, target)
        if (!keepSelection) {
          setSelected(new Set())
          setAnchor(null)
        }
      } catch (err) {
        setError((err as Error).message)
        setPathText(path)
      } finally {
        setLoading(false)
      }
    },
    [sessionId, path]
  )

  // Ask the session what it can do once it is connected.
  useEffect(() => {
    if (!sessionId || !connected) return
    let alive = true
    window.api.fs
      .info(sessionId)
      .then((i) => {
        if (!alive) return
        if (!i) return setInfo('none')
        setInfo(i)
        void (async () => {
          const start = cwdCache.get(sessionId) ?? i.home
          setLoading(true)
          try {
            const list = await window.api.fs.list(sessionId, start)
            if (!alive) return
            setEntries(list)
            setPath(start)
            setPathText(start)
            cwdCache.set(sessionId, start)
            setError(null)
          } catch (err) {
            if (alive) setError((err as Error).message)
          } finally {
            if (alive) setLoading(false)
          }
        })()
      })
      .catch((err: Error) => alive && (setInfo('none'), setError(err.message)))
    return () => {
      alive = false
    }
  }, [sessionId, connected])

  // Refresh after an upload finishes.
  const mine = useMemo(
    () => Object.values(transfers).filter((t) => t.sessionId === sessionId),
    [transfers, sessionId]
  )
  useEffect(() => {
    let refresh = false
    for (const t of mine) {
      if (t.state === 'done' && t.direction === 'up' && !seenDone.current.has(t.id)) {
        seenDone.current.add(t.id)
        refresh = true
      }
    }
    if (refresh && path) void load(path, true)
  }, [mine, path, load])

  const visible = useMemo(() => {
    const list = entries.filter((e) => showHidden || !e.name.startsWith('.'))
    const { key, dir } = sort
    return list.sort((a, b) => {
      if (a.type !== b.type) return a.type === 'dir' ? -1 : 1
      const v =
        key === 'name'
          ? a.name.localeCompare(b.name, undefined, { numeric: true, sensitivity: 'base' })
          : key === 'size'
            ? a.size - b.size
            : a.mtime - b.mtime
      return v * dir
    })
  }, [entries, showHidden, sort])

  const full = (name: string): string => joinPath(path, name, sep)
  const selectedEntries = visible.filter((e) => selected.has(e.name))

  // ---- actions --------------------------------------------------------------
  const open = (e: FileEntry): void => {
    if (e.type === 'dir') void load(full(e.name))
    else if (sessionId)
      void window.api.fs
        .download(sessionId, [full(e.name)])
        .catch((err: Error) => setError(err.message))
  }

  const download = (): void => {
    if (!sessionId || !selectedEntries.length) return
    window.api.fs
      .download(
        sessionId,
        selectedEntries.map((e) => full(e.name))
      )
      .catch((err: Error) => setError(err.message))
  }

  const upload = (files?: string[]): void => {
    if (!sessionId || !path) return
    window.api.fs.upload(sessionId, path, files).catch((err: Error) => setError(err.message))
  }

  const remove = async (): Promise<void> => {
    if (!sessionId || !selectedEntries.length) return
    const names = selectedEntries.map((e) => e.name)
    const ok = await confirmDialog({
      title: names.length === 1 ? `Delete “${names[0]}”?` : `Delete ${names.length} items?`,
      message:
        (selectedEntries.some((e) => e.type === 'dir')
          ? 'Folders are deleted with everything inside them. '
          : '') +
        'This cannot be undone.' +
        (info !== 'none' && info?.simulated
          ? ''
          : `\n\n${names.slice(0, 6).join('\n')}${names.length > 6 ? '\n…' : ''}`),
      confirmLabel: 'Delete',
      danger: true
    })
    if (!ok) return
    try {
      await window.api.fs.remove(sessionId, names.map(full))
    } catch (err) {
      setError((err as Error).message)
    }
    void load(path)
  }

  const mkdir = async (name: string | null): Promise<void> => {
    setCreating(false)
    listRef.current?.focus()
    if (!sessionId || !name?.trim()) return
    try {
      await window.api.fs.mkdir(sessionId, full(name.trim()))
      await load(path)
      setSelected(new Set([name.trim()]))
    } catch (err) {
      setError((err as Error).message)
    }
  }

  const rename = async (from: string, to: string | null): Promise<void> => {
    setRenaming(null)
    listRef.current?.focus()
    if (!sessionId || !to?.trim() || to === from) return
    try {
      await window.api.fs.rename(sessionId, full(from), full(to.trim()))
      await load(path)
      setSelected(new Set([to.trim()]))
    } catch (err) {
      setError((err as Error).message)
    }
  }

  const cdHere = (): void => {
    const h = paneHandle(pane.id)
    if (!h || !path) return
    const quoted = sep === '\\' ? `"${path}"` : `'${path.replace(/'/g, `'\\''`)}'`
    h.write(`cd ${sep === '\\' ? '' : '-- '}${quoted}\r`)
    h.focus()
  }

  const click = (e: React.MouseEvent, entry: FileEntry): void => {
    listRef.current?.focus()
    if (e.shiftKey && anchor) {
      const a = visible.findIndex((x) => x.name === anchor)
      const b = visible.findIndex((x) => x.name === entry.name)
      setSelected(new Set(visible.slice(Math.min(a, b), Math.max(a, b) + 1).map((x) => x.name)))
    } else if (e.metaKey || e.ctrlKey) {
      setSelected((s) => {
        const n = new Set(s)
        if (!n.delete(entry.name)) n.add(entry.name)
        return n
      })
      setAnchor(entry.name)
    } else {
      setSelected(new Set([entry.name]))
      setAnchor(entry.name)
    }
  }

  const onKeyDown = (e: React.KeyboardEvent): void => {
    const mod = e.metaKey || e.ctrlKey
    const idx = visible.findIndex((x) => x.name === anchor)
    const step = (d: number): void => {
      const next =
        visible[
          Math.max(
            0,
            Math.min(visible.length - 1, (idx < 0 ? (d > 0 ? -1 : visible.length) : idx) + d)
          )
        ]
      if (!next) return
      if (e.shiftKey && anchor) {
        const b = visible.findIndex((x) => x.name === next.name)
        const a = Math.max(0, idx)
        setSelected(new Set(visible.slice(Math.min(a, b), Math.max(a, b) + 1).map((x) => x.name)))
        setAnchor(next.name)
      } else {
        setSelected(new Set([next.name]))
        setAnchor(next.name)
      }
      listRef.current
        ?.querySelector(`[data-name="${CSS.escape(next.name)}"]`)
        ?.scrollIntoView({ block: 'nearest' })
    }
    if (e.key === 'ArrowDown') (e.preventDefault(), step(1))
    else if (e.key === 'ArrowUp') (e.preventDefault(), step(-1))
    else if (e.key === 'Enter' && selectedEntries.length === 1) open(selectedEntries[0])
    else if (e.key === 'Backspace' || (e.key === 'ArrowLeft' && e.altKey))
      (e.preventDefault(), void load(parentPath(path, sep)))
    else if (e.key === 'Delete') void remove()
    else if (e.key === 'F2' && selectedEntries.length === 1) setRenaming(selectedEntries[0].name)
    else if (mod && e.key.toLowerCase() === 'a')
      (e.preventDefault(), setSelected(new Set(visible.map((x) => x.name))))
    else if (e.key === 'F5' || (mod && e.key.toLowerCase() === 'r'))
      (e.preventDefault(), void load(path, true))
  }

  const rowMenu = (e: React.MouseEvent, entry: FileEntry | null): void => {
    if (entry && !selected.has(entry.name)) {
      setSelected(new Set([entry.name]))
      setAnchor(entry.name)
    }
    const one = entry && selectedEntries.length <= 1
    showMenu(e, [
      ...(entry
        ? [
            { label: entry.type === 'dir' ? 'Open' : 'Download', onClick: () => open(entry) },
            { label: 'Download…', onClick: download, disabled: false },
            { separator: true as const },
            {
              label: 'Rename',
              shortcut: 'F2',
              disabled: !one,
              onClick: () => setRenaming(entry.name)
            },
            {
              label: 'Copy path',
              onClick: () => window.api.clipboard.writeText(full(entry.name))
            },
            { label: 'Delete…', shortcut: 'Del', danger: true, onClick: remove },
            { separator: true as const }
          ]
        : []),
      { label: 'Upload files…', onClick: () => upload() },
      { label: 'New folder', onClick: () => setCreating(true) },
      { label: 'Refresh', shortcut: 'F5', onClick: () => load(path, true) },
      { label: 'cd here in terminal', onClick: cdHere }
    ])
  }

  const onDrop = (e: React.DragEvent, intoDir?: string): void => {
    e.preventDefault()
    e.stopPropagation()
    setDragOver(null)
    const paths = [...e.dataTransfer.files].map((f) => window.api.fs.pathFor(f)).filter(Boolean)
    if (!paths.length || !sessionId) return
    window.api.fs
      .upload(sessionId, intoDir ? full(intoDir) : path, paths)
      .catch((err: Error) => setError(err.message))
  }

  // ---- render ---------------------------------------------------------------
  if (!sessionId || !connected) {
    return (
      <Shell>
        <Empty>{pane.status === 'connecting' ? 'Connecting…' : 'Connect to browse files.'}</Empty>
      </Shell>
    )
  }
  if (info === 'none') {
    return (
      <Shell>
        <Empty>
          This session has no file view.
          {error && <span className="mt-1 block text-destructive">{error}</span>}
        </Empty>
      </Shell>
    )
  }
  if (!info) {
    return (
      <Shell>
        <Empty>Opening file view…</Empty>
      </Shell>
    )
  }

  const showMode = width >= 430
  const showTime = width >= 300
  const activeTransfers = mine.filter((t) => t.state === 'active').length
  const SortHead = ({
    k,
    label,
    className
  }: {
    k: SortKey
    label: string
    className?: string
  }): React.JSX.Element => (
    <button
      className={cn('flex items-center gap-0.5 hover:text-foreground', className)}
      onClick={() =>
        setSort((s) => (s.key === k ? { key: k, dir: -s.dir as 1 | -1 } : { key: k, dir: 1 }))
      }
    >
      {label}
      {sort.key === k &&
        (sort.dir === 1 ? (
          <ArrowUp className="h-2.5 w-2.5" />
        ) : (
          <ArrowDown className="h-2.5 w-2.5" />
        ))}
    </button>
  )

  return (
    <div
      ref={rootRef}
      className="relative flex h-full min-w-0 flex-col bg-sidebar"
      onDragOver={(e) => {
        if (e.dataTransfer.types.includes('Files')) {
          e.preventDefault()
          setDragOver((d) => d ?? '')
        }
      }}
      onDragLeave={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node)) setDragOver(null)
      }}
      onDrop={(e) => onDrop(e)}
    >
      <div
        className={cn(
          'flex h-5 shrink-0 items-center gap-1.5 border-b border-border px-2 text-2xs font-medium uppercase tracking-wider',
          info.simulated ? 'bg-warning/10 text-warning' : 'text-muted-foreground'
        )}
      >
        <span
          className={cn(
            'dot',
            info.simulated
              ? 'bg-warning'
              : info.label === 'SFTP'
                ? 'bg-success'
                : 'bg-muted-foreground'
          )}
        />
        {info.simulated
          ? 'Simulated filesystem'
          : info.label === 'SFTP'
            ? 'SFTP · remote files'
            : 'Local files'}
        <span className="ml-auto font-mono normal-case">
          {loading ? 'loading…' : `${visible.length} items`}
        </span>
      </div>

      <div className="flex shrink-0 items-center gap-0.5 border-b border-border px-1 py-0.5">
        <Tool title="Parent folder (Backspace)" onClick={() => load(parentPath(path, sep))}>
          <ArrowUp className="h-3.5 w-3.5" />
        </Tool>
        <Tool title="Home" onClick={() => load(info.home)}>
          <Home className="h-3.5 w-3.5" />
        </Tool>
        <Tool title="Refresh (F5)" onClick={() => load(path, true)}>
          <RefreshCw className="h-3.5 w-3.5" />
        </Tool>
        <span className="mx-0.5 h-3.5 w-px bg-border" />
        <Tool title="Upload files…" onClick={() => upload()}>
          <Upload className="h-3.5 w-3.5" />
        </Tool>
        <Tool title="Download selected" disabled={!selectedEntries.length} onClick={download}>
          <Download className="h-3.5 w-3.5" />
        </Tool>
        <Tool title="New folder" onClick={() => setCreating(true)}>
          <FolderPlus className="h-3.5 w-3.5" />
        </Tool>
        <Tool title="Delete selected (Del)" disabled={!selectedEntries.length} onClick={remove}>
          <Trash2 className="h-3.5 w-3.5" />
        </Tool>
        <span className="mx-0.5 h-3.5 w-px bg-border" />
        <Tool title="cd to this folder in the terminal" onClick={cdHere}>
          <SquareTerminal className="h-3.5 w-3.5" />
        </Tool>
        <Tool
          title={showHidden ? 'Hide dotfiles' : 'Show dotfiles'}
          onClick={() => setShowHidden((v) => !v)}
        >
          {showHidden ? <Eye className="h-3.5 w-3.5" /> : <EyeOff className="h-3.5 w-3.5" />}
        </Tool>
      </div>

      <form
        className="shrink-0 border-b border-border p-1"
        onSubmit={(e) => {
          e.preventDefault()
          void load(pathText.trim() || path)
        }}
      >
        <input
          value={pathText}
          onChange={(e) => setPathText(e.target.value)}
          onFocus={(e) => e.currentTarget.select()}
          onKeyDown={(e) => e.key === 'Escape' && (setPathText(path), listRef.current?.focus())}
          spellCheck={false}
          aria-label="Current path"
          className="h-6 w-full rounded-sm border border-border bg-background px-2 font-mono text-xs outline-none focus:border-primary"
        />
      </form>

      {error && (
        <div className="flex shrink-0 items-start gap-1.5 border-b border-destructive/40 bg-destructive/10 px-2 py-1 text-xs text-destructive">
          <AlertTriangle className="mt-px h-3 w-3 shrink-0" />
          <span className="min-w-0 flex-1 break-words">{error}</span>
          <button onClick={() => setError(null)}>
            <X className="h-3 w-3" />
          </button>
        </div>
      )}

      <div className="flex h-5 shrink-0 items-center border-b border-border px-2 text-2xs text-muted-foreground">
        <SortHead k="name" label="Name" className="min-w-0 flex-1" />
        <SortHead k="size" label="Size" className="w-16 justify-end" />
        {showTime && <SortHead k="mtime" label="Modified" className="w-[108px] pl-3" />}
        {showMode && <span className="w-[84px] pl-3">Mode</span>}
        {showMode && <span className="w-14 pl-2">Owner</span>}
      </div>

      <div
        ref={listRef}
        tabIndex={0}
        role="listbox"
        aria-multiselectable
        onKeyDown={onKeyDown}
        onClick={(e) => e.target === e.currentTarget && setSelected(new Set())}
        onContextMenu={(e) => rowMenu(e, null)}
        className="min-h-0 flex-1 overflow-y-auto outline-none"
      >
        {creating && (
          <InlineName
            icon={<Folder className="h-3.5 w-3.5 shrink-0 text-primary" />}
            initial="new-folder"
            onDone={mkdir}
          />
        )}
        {visible.slice(0, 4000).map((e) => {
          const isSel = selected.has(e.name)
          if (renaming === e.name) {
            return (
              <InlineName
                key={e.name}
                icon={
                  e.type === 'dir' ? (
                    <Folder className="h-3.5 w-3.5 shrink-0 text-primary" />
                  ) : (
                    <FileIcon className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
                  )
                }
                initial={e.name}
                onDone={(v) => rename(e.name, v)}
              />
            )
          }
          return (
            <div
              key={e.name}
              data-name={e.name}
              role="option"
              aria-selected={isSel}
              onClick={(ev) => click(ev, e)}
              onDoubleClick={() => open(e)}
              onContextMenu={(ev) => rowMenu(ev, e)}
              onDragOver={(ev) => {
                if (e.type === 'dir' && ev.dataTransfer.types.includes('Files')) {
                  ev.preventDefault()
                  ev.stopPropagation()
                  setDragOver(e.name)
                }
              }}
              onDrop={(ev) => e.type === 'dir' && onDrop(ev, e.name)}
              className={cn(
                'flex h-5 items-center px-2 text-sm',
                isSel ? 'bg-primary/25' : 'hover:bg-accent/60',
                dragOver === e.name && 'outline outline-1 -outline-offset-1 outline-primary'
              )}
            >
              <span className="flex min-w-0 flex-1 items-center gap-1.5">
                {e.type === 'dir' ? (
                  <Folder className="h-3.5 w-3.5 shrink-0 text-primary" />
                ) : (
                  <FileIcon className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
                )}
                <span
                  className={cn(
                    'truncate font-mono text-xs',
                    e.name.startsWith('.') && 'text-muted-foreground'
                  )}
                >
                  {e.name}
                </span>
                {e.link && <Link2 className="h-3 w-3 shrink-0 text-muted-foreground" />}
              </span>
              <span className="w-16 text-right font-mono text-2xs text-muted-foreground">
                {e.type === 'dir' ? '' : formatSize(e.size)}
              </span>
              {showTime && (
                <span className="w-[108px] pl-3 font-mono text-2xs text-muted-foreground">
                  {fmtTime(e.mtime)}
                </span>
              )}
              {showMode && (
                <span className="w-[84px] pl-3 font-mono text-2xs text-muted-foreground">
                  {e.mode}
                </span>
              )}
              {showMode && (
                <span className="w-14 truncate pl-2 font-mono text-2xs text-muted-foreground">
                  {e.owner}
                </span>
              )}
            </div>
          )
        })}
        {!loading && visible.length === 0 && !creating && (
          <Empty>Empty folder. Drop files here to upload.</Empty>
        )}
      </div>

      {mine.length > 0 && (
        <div className="shrink-0 border-t border-border">
          <div className="flex h-5 items-center px-2 text-2xs uppercase tracking-wider text-muted-foreground">
            Transfers{activeTransfers ? ` · ${activeTransfers} active` : ''}
            <button
              className="ml-auto normal-case hover:text-foreground"
              onClick={() => sessionId && clearTransfers(sessionId)}
            >
              clear finished
            </button>
          </div>
          <div className="max-h-28 overflow-y-auto pb-1">
            {mine.slice(-8).map((t) => (
              <div key={t.id} className="px-2 py-0.5 text-xs">
                <div className="flex items-center gap-1.5">
                  {t.direction === 'up' ? (
                    <Upload className="h-3 w-3 shrink-0 text-muted-foreground" />
                  ) : (
                    <Download className="h-3 w-3 shrink-0 text-muted-foreground" />
                  )}
                  <span className="min-w-0 flex-1 truncate font-mono text-2xs">{t.name}</span>
                  <span
                    className={cn(
                      'font-mono text-2xs',
                      t.state === 'error'
                        ? 'text-destructive'
                        : t.state === 'done'
                          ? 'text-success'
                          : 'text-muted-foreground'
                    )}
                  >
                    {t.state === 'error'
                      ? 'failed'
                      : t.state === 'done'
                        ? formatSize(t.total)
                        : `${t.total ? Math.round((t.transferred / t.total) * 100) : 0}%`}
                  </span>
                </div>
                {t.state === 'active' && (
                  <div className="mt-0.5 h-px bg-border">
                    <div
                      className="h-px bg-primary"
                      style={{ width: `${t.total ? (t.transferred / t.total) * 100 : 5}%` }}
                    />
                  </div>
                )}
                {t.error && (
                  <div className="truncate text-2xs text-destructive" title={t.error}>
                    {t.error}
                  </div>
                )}
              </div>
            ))}
          </div>
        </div>
      )}

      {dragOver === '' && (
        <div className="pointer-events-none absolute inset-0 z-10 flex items-center justify-center border border-dashed border-primary bg-primary/10 text-xs text-foreground">
          Drop to upload to {baseName(path, sep) || path}
        </div>
      )}
    </div>
  )
}

function Shell({ children }: { children: React.ReactNode }): React.JSX.Element {
  return <div className="flex h-full min-w-0 flex-col bg-sidebar">{children}</div>
}

function Empty({ children }: { children: React.ReactNode }): React.JSX.Element {
  return <div className="px-3 py-4 text-xs text-muted-foreground">{children}</div>
}

function Tool({
  title,
  onClick,
  disabled,
  children
}: {
  title: string
  onClick: () => void
  disabled?: boolean
  children: React.ReactNode
}): React.JSX.Element {
  return (
    <button
      title={title}
      aria-label={title}
      disabled={disabled}
      onClick={onClick}
      className="flex h-5 w-5 items-center justify-center rounded-sm text-muted-foreground hover:bg-accent hover:text-foreground disabled:opacity-30 disabled:hover:bg-transparent"
    >
      {children}
    </button>
  )
}

function InlineName({
  icon,
  initial,
  onDone
}: {
  icon: React.ReactNode
  initial: string
  onDone: (value: string | null) => void
}): React.JSX.Element {
  const [value, setValue] = useState(initial)
  const done = useRef(false)
  const finish = (v: string | null): void => {
    if (done.current) return
    done.current = true
    onDone(v)
  }
  return (
    <div className="flex h-5 items-center gap-1.5 bg-primary/15 px-2">
      {icon}
      <input
        autoFocus
        value={value}
        spellCheck={false}
        onFocus={(e) => e.currentTarget.select()}
        onChange={(e) => setValue(e.target.value)}
        onBlur={() => finish(null)}
        onKeyDown={(e) => {
          e.stopPropagation()
          if (e.key === 'Enter') finish(value)
          if (e.key === 'Escape') finish(null)
        }}
        className="h-4 min-w-0 flex-1 border border-primary bg-background px-1 font-mono text-xs outline-none"
      />
    </div>
  )
}
