import { useEffect, useRef, useState } from 'react'
import {
  Download,
  Loader2,
  Plus,
  Radar,
  Search,
  Server,
  TerminalSquare,
  Trash2,
  X
} from 'lucide-react'
import TerminalPane, { type SessionStatus, type TerminalSession, type TerminalPaneHandle } from '@renderer/components/TerminalPane'
import DeviceAnalysisPanel from '@renderer/components/DeviceAnalysisPanel'
import { Button } from '@renderer/components/ui/button'
import { Input } from '@renderer/components/ui/input'
import { cn } from '@renderer/lib/utils'
import type { DeviceAnalysis, SshProfile } from '../../../shared/types'

export interface TerminalWorkspaceHandle {
  openLocal: () => void
  openSsh: (profile: SshProfile) => void
}

interface TerminalWorkspaceProps {
  onActiveBufferChange: (getBuffer: () => string) => void
  registerOpeners: (openers: TerminalWorkspaceHandle) => void
}

const statusColor: Record<SessionStatus, string> = {
  connecting: 'bg-yellow-400 animate-pulse',
  connected: 'bg-primary',
  closed: 'bg-muted-foreground',
  error: 'bg-destructive'
}

export default function TerminalWorkspace({
  onActiveBufferChange,
  registerOpeners
}: TerminalWorkspaceProps): React.JSX.Element {
  const [tabs, setTabs] = useState<TerminalSession[]>([])
  const [activeId, setActiveId] = useState<string | null>(null)
  const [statuses, setStatuses] = useState<Record<string, SessionStatus>>({})
  const [searchOpen, setSearchOpen] = useState(false)
  const [searchTerm, setSearchTerm] = useState('')
  const [analysisOpen, setAnalysisOpen] = useState(false)
  const [analysisLoading, setAnalysisLoading] = useState(false)
  const [analysisError, setAnalysisError] = useState<string | null>(null)
  const [analysisResult, setAnalysisResult] = useState<DeviceAnalysis | null>(null)
  const paneRefs = useRef<Record<string, TerminalPaneHandle | null>>({})

  useEffect(() => {
    registerOpeners({ openLocal, openSsh })
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  useEffect(() => {
    onActiveBufferChange(() => (activeId ? paneRefs.current[activeId]?.getBuffer() ?? '' : ''))
  }, [activeId, onActiveBufferChange])

  function openLocal(): void {
    const id = crypto.randomUUID()
    const count = tabs.filter((t) => t.kind === 'local').length + 1
    setTabs((t) => [...t, { id, kind: 'local', title: `Local ${count > 1 ? count : ''}`.trim() }])
    setActiveId(id)
  }

  function openSsh(profile: SshProfile): void {
    const existing = tabs.find((t) => t.kind === 'ssh' && t.profile?.id === profile.id)
    if (existing) {
      setActiveId(existing.id)
      return
    }
    const id = crypto.randomUUID()
    setTabs((t) => [...t, { id, kind: 'ssh', title: profile.name, profile }])
    setActiveId(id)
  }

  function closeTab(id: string, e?: React.MouseEvent): void {
    e?.stopPropagation()
    setTabs((prev) => {
      const idx = prev.findIndex((t) => t.id === id)
      const next = prev.filter((t) => t.id !== id)
      if (activeId === id) {
        const fallback = next[idx] ?? next[idx - 1] ?? null
        setActiveId(fallback?.id ?? null)
      }
      return next
    })
    delete paneRefs.current[id]
  }

  async function handleExportRaw(): Promise<void> {
    if (!activeId) return
    const tab = tabs.find((t) => t.id === activeId)
    const buffer = paneRefs.current[activeId]?.getBuffer() ?? ''
    const name = `${tab?.title.replace(/\s+/g, '-').toLowerCase() || 'session'}.txt`
    await window.api.files.saveText(name, buffer)
  }

  async function handleAnalyze(): Promise<void> {
    if (!activeId) return
    const buffer = paneRefs.current[activeId]?.getBuffer() ?? ''
    setAnalysisOpen(true)
    setAnalysisResult(null)
    setAnalysisError(null)

    const settings = await window.api.ai.getSettings()
    if (!settings) {
      setAnalysisError(
        'No AI provider configured yet. Open the AI Assistant panel (top right) and add your API key first.'
      )
      return
    }

    setAnalysisLoading(true)
    try {
      const result = await window.api.ai.analyzeDevice(settings, buffer)
      setAnalysisResult(result)
    } catch (err) {
      setAnalysisError((err as Error).message)
    } finally {
      setAnalysisLoading(false)
    }
  }

  if (tabs.length === 0) {
    return (
      <div className="flex h-full w-full flex-col items-center justify-center gap-4 bg-background text-center">
        <TerminalSquare className="h-10 w-10 text-primary/60" />
        <div>
          <p className="text-sm font-medium">No terminal open</p>
          <p className="text-xs text-muted-foreground">
            Start a local shell or pick a connection from the sidebar.
          </p>
        </div>
        <Button size="sm" onClick={openLocal}>
          <Plus className="mr-1.5 h-3.5 w-3.5" /> Open local terminal
        </Button>
      </div>
    )
  }

  return (
    <div className="flex h-full w-full flex-col bg-background">
      <div className="flex h-9 shrink-0 items-center gap-1 border-b border-border bg-sidebar px-1.5">
        <div className="flex flex-1 items-center gap-1 overflow-x-auto">
          {tabs.map((tab) => {
            const status = statuses[tab.id] ?? 'connecting'
            const isActive = tab.id === activeId
            return (
              <button
                key={tab.id}
                onClick={() => setActiveId(tab.id)}
                className={cn(
                  'group flex shrink-0 items-center gap-2 rounded-t-md border-b-2 px-3 py-1.5 text-xs transition-colors',
                  isActive
                    ? 'border-primary bg-background text-foreground'
                    : 'border-transparent text-muted-foreground hover:bg-accent'
                )}
              >
                <span className={cn('h-1.5 w-1.5 shrink-0 rounded-full', statusColor[status])} />
                {tab.kind === 'local' ? (
                  <TerminalSquare className="h-3 w-3 shrink-0" />
                ) : (
                  <Server className="h-3 w-3 shrink-0" />
                )}
                <span className="max-w-[10rem] truncate">{tab.title}</span>
                <X
                  className="h-3 w-3 shrink-0 opacity-0 hover:text-destructive group-hover:opacity-100"
                  onClick={(e) => closeTab(tab.id, e)}
                />
              </button>
            )
          })}
        </div>
        <Button size="icon" variant="ghost" className="h-7 w-7" onClick={openLocal} title="New local terminal">
          <Plus className="h-3.5 w-3.5" />
        </Button>
        <Button
          size="icon"
          variant={searchOpen ? 'default' : 'ghost'}
          className="h-7 w-7"
          onClick={() => setSearchOpen((v) => !v)}
          title="Search"
        >
          <Search className="h-3.5 w-3.5" />
        </Button>
        <Button
          size="icon"
          variant="ghost"
          className="h-7 w-7"
          onClick={() => activeId && paneRefs.current[activeId]?.clear()}
          title="Clear terminal"
        >
          <Trash2 className="h-3.5 w-3.5" />
        </Button>
        <div className="mx-1 h-4 w-px bg-border" />
        <Button
          size="icon"
          variant="ghost"
          className="h-7 w-7"
          onClick={handleExportRaw}
          title="Export session output"
        >
          <Download className="h-3.5 w-3.5" />
        </Button>
        <Button
          size="sm"
          variant="outline"
          className="h-7 gap-1.5 px-2 text-xs"
          onClick={handleAnalyze}
          title="Detect hardware & analyze with AI"
        >
          <Radar className="h-3.5 w-3.5 text-primary" /> Analyze
        </Button>
      </div>

      {searchOpen && (
        <div className="flex shrink-0 items-center gap-2 border-b border-border bg-sidebar px-2 py-1.5">
          <Input
            autoFocus
            value={searchTerm}
            onChange={(e) => setSearchTerm(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && activeId) paneRefs.current[activeId]?.findNext(searchTerm)
              if (e.key === 'Escape') setSearchOpen(false)
            }}
            placeholder="Find in terminal..."
            className="h-7 max-w-xs text-xs"
          />
          <Button
            size="sm"
            variant="ghost"
            className="h-7 px-2 text-xs"
            onClick={() => activeId && paneRefs.current[activeId]?.findPrevious(searchTerm)}
          >
            Prev
          </Button>
          <Button
            size="sm"
            variant="ghost"
            className="h-7 px-2 text-xs"
            onClick={() => activeId && paneRefs.current[activeId]?.findNext(searchTerm)}
          >
            Next
          </Button>
        </div>
      )}

      <div className="relative min-h-0 flex-1 p-2">
        <div className="h-full w-full overflow-hidden rounded-lg border border-border bg-[#0f1219] shadow-[0_0_0_1px_rgba(45,212,167,0.08),0_8px_30px_-12px_rgba(0,0,0,0.6)]">
          {tabs.map((tab) => (
            <TerminalPane
              key={tab.id}
              ref={(handle) => {
                paneRefs.current[tab.id] = handle
              }}
              session={tab}
              active={tab.id === activeId}
              onStatusChange={(id, status) => setStatuses((s) => ({ ...s, [id]: status }))}
            />
          ))}
        </div>
        {activeId && statuses[activeId] === 'connecting' && (
          <div className="pointer-events-none absolute inset-2 flex items-center justify-center gap-2 rounded-lg text-xs text-muted-foreground">
            <Loader2 className="h-3.5 w-3.5 animate-spin" /> Connecting...
          </div>
        )}
      </div>

      <DeviceAnalysisPanel
        open={analysisOpen}
        onOpenChange={setAnalysisOpen}
        loading={analysisLoading}
        error={analysisError}
        analysis={analysisResult}
      />
    </div>
  )
}
