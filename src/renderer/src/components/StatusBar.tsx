import { useEffect, useState } from 'react'
import { useActivePane, useWorkspace } from '@renderer/store/workspace'
import { paneHandle } from '@renderer/lib/paneRegistry'
import { cn } from '@renderer/lib/utils'
import { StatusDot } from '@renderer/components/PaneView'

export default function StatusBar(): React.JSX.Element {
  const pane = useActivePane()
  const tabCount = useWorkspace((s) => s.tabs.length)
  const fontSize = useWorkspace((s) => s.ui.fontSize)
  const active = useWorkspace(
    (s) => Object.values(s.transfers).filter((t) => t.state === 'active').length
  )
  const [size, setSize] = useState('')

  useEffect(() => {
    const read = (): void => {
      const h = paneHandle(pane?.id)
      setSize(h ? `${h.cols()}×${h.rows()}` : '')
    }
    read()
    const t = setInterval(read, 800)
    return () => clearInterval(t)
  }, [pane?.id])

  const p = pane?.profile
  const mac = window.api.platform === 'darwin'
  const kind =
    p?.type === 'sim'
      ? 'SIMULATED, no network'
      : p?.type === 'ssh'
        ? 'SSH · real connection'
        : p?.type === 'local'
          ? 'LOCAL shell'
          : ''

  return (
    <footer className="flex h-6 shrink-0 items-center gap-3 border-t border-border bg-chrome px-2 font-mono text-2xs text-muted-foreground">
      {p ? (
        <>
          <span className="flex items-center gap-1.5">
            <StatusDot status={pane!.status} />
            <span className="text-foreground">{pane!.status}</span>
          </span>
          <span className="truncate">
            {p.type === 'local'
              ? 'localhost'
              : `${p.username ? p.username + '@' : ''}${p.host}:${p.port}`}
          </span>
          <span className={cn(p.type === 'sim' && 'font-semibold text-warning')}>{kind}</span>
          {pane!.error && <span className="truncate text-destructive">{pane!.error}</span>}
        </>
      ) : (
        <span>No session</span>
      )}
      <span className="ml-auto" />
      {active > 0 && (
        <span className="text-primary">
          {active} transfer{active > 1 ? 's' : ''}
        </span>
      )}
      {size && <span>{size}</span>}
      <span>{fontSize}px</span>
      <span>
        {tabCount} tab{tabCount === 1 ? '' : 's'}
      </span>
      <span>
        <span className="kbd">{mac ? '⌘P' : 'Ctrl+Shift+P'}</span> commands
      </span>
    </footer>
  )
}
