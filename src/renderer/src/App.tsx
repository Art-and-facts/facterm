import { useEffect } from 'react'
import { useWorkspace, applyTheme, useActivePane } from '@renderer/store/workspace'
import { startSessionBus } from '@renderer/lib/sessionBus'
import { paneHandle } from '@renderer/lib/paneRegistry'
import { runCommand, useAnalysis } from '@renderer/lib/commands'
import Toolbar from '@renderer/components/Toolbar'
import Sidebar from '@renderer/components/Sidebar'
import TabBar from '@renderer/components/TabBar'
import Workspace from '@renderer/components/Workspace'
import StatusBar from '@renderer/components/StatusBar'
import CommandPalette from '@renderer/components/CommandPalette'
import SessionDialog from '@renderer/components/SessionDialog'
import AIChatPanel from '@renderer/components/AIChatPanel'
import DeviceAnalysisPanel from '@renderer/components/DeviceAnalysisPanel'
import { ContextMenuHost } from '@renderer/components/ContextMenu'
import { DialogHost } from '@renderer/lib/dialogs'

const isMac = window.api.platform === 'darwin'

export default function App(): React.JSX.Element {
  const loaded = useWorkspace((s) => s.loaded)
  const ui = useWorkspace((s) => s.ui)
  const setUi = useWorkspace((s) => s.setUi)
  const pane = useActivePane()
  const analysis = useAnalysis()

  useEffect(() => {
    applyTheme(useWorkspace.getState().ui.theme)
    startSessionBus()
    void useWorkspace.getState().init()
    return window.api.menu.onCommand(runCommand)
  }, [])

  // Cmd+1..9 (macOS) / Alt+1..9 jump to a tab. They are not menu items, so
  // the page sees them directly.
  useEffect(() => {
    const onKey = (e: KeyboardEvent): void => {
      const chord = isMac
        ? e.metaKey && !e.ctrlKey && !e.altKey
        : e.altKey && !e.ctrlKey && !e.metaKey
      if (!chord || e.shiftKey || !/^[1-9]$/.test(e.key)) return
      const { tabs, selectTab } = useWorkspace.getState()
      const target = e.key === '9' ? tabs[tabs.length - 1] : tabs[Number(e.key) - 1]
      if (target) {
        e.preventDefault()
        selectTab(target.id)
      }
    }
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [])

  // Opening the sidebar from the keyboard should land in its search box.
  useEffect(() => {
    if (ui.sidebar && loaded) document.getElementById('session-search')?.focus()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ui.sidebar])

  const startSidebarDrag = (e: React.PointerEvent): void => {
    e.preventDefault()
    const el = e.currentTarget as HTMLElement
    el.setPointerCapture(e.pointerId)
    const left = el.parentElement!.getBoundingClientRect().left
    const move = (ev: PointerEvent): void =>
      setUi({ sidebarW: Math.max(180, Math.min(520, ev.clientX - left)) })
    const up = (): void => {
      el.removeEventListener('pointermove', move)
      el.removeEventListener('pointerup', up)
    }
    el.addEventListener('pointermove', move)
    el.addEventListener('pointerup', up)
  }

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden">
      <Toolbar />
      <div className="flex min-h-0 flex-1">
        {ui.sidebar && (
          <>
            <div className="shrink-0" style={{ width: ui.sidebarW }}>
              <Sidebar />
            </div>
            <div
              className="w-[5px] shrink-0 cursor-col-resize border-x border-border bg-sidebar hover:bg-primary/40"
              onPointerDown={startSidebarDrag}
              title="Drag to resize"
            />
          </>
        )}
        <main className="flex min-w-0 flex-1 flex-col">
          <TabBar />
          <Workspace />
        </main>
        <AIChatPanel
          open={ui.ai}
          onClose={() => setUi({ ai: false })}
          getTerminalBuffer={() => paneHandle(pane?.id)?.getBuffer() ?? ''}
          onInsertCommand={(text) => {
            const h = paneHandle(pane?.id)
            h?.write(text)
            h?.focus()
          }}
        />
      </div>
      <StatusBar />

      <DeviceAnalysisPanel
        open={analysis.open}
        onOpenChange={(open) => useAnalysis.setState({ open })}
        loading={analysis.loading}
        error={analysis.error}
        analysis={analysis.result}
        source={analysis.source}
      />
      <SessionDialog />
      <CommandPalette />
      <ContextMenuHost />
      <DialogHost />
    </div>
  )
}
