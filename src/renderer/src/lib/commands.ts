import { create } from 'zustand'
import { activePaneOf, activeTabOf, localProfile, useWorkspace } from '@renderer/store/workspace'
import { paneHandle } from '@renderer/lib/paneRegistry'
import { quickParseDevice } from '../../../shared/deviceParsers'
import type { AnalysisSource } from '@renderer/components/DeviceAnalysisPanel'
import type { DeviceAnalysis } from '../../../shared/types'

/** State behind the device-analysis dialog (Quick scan / AI analyze). */
export const useAnalysis = create<{
  open: boolean
  loading: boolean
  error: string | null
  result: DeviceAnalysis | null
  source: AnalysisSource
}>(() => ({ open: false, loading: false, error: null, result: null, source: 'local' }))

const activeBuffer = (): string => {
  const pane = activePaneOf(useWorkspace.getState())
  return paneHandle(pane?.id)?.getBuffer() ?? ''
}

function quickScan(): void {
  const result = quickParseDevice(activeBuffer())
  useAnalysis.setState({
    open: true,
    loading: false,
    source: 'local',
    result,
    error: result
      ? null
      : 'No recognized command output in this session (Cisco "show ip interface brief" / Juniper "show interfaces terse" supported). Try Analyze for AI-based parsing instead.'
  })
}

async function analyze(): Promise<void> {
  const buffer = activeBuffer()
  useAnalysis.setState({ open: true, source: 'ai', result: null, error: null })
  const settings = await window.api.ai.getSettings()
  if (!settings) {
    useAnalysis.setState({
      error: 'No AI provider configured yet. Open the AI panel and add your API key first.'
    })
    return
  }
  useAnalysis.setState({ loading: true })
  try {
    useAnalysis.setState({ result: await window.api.ai.analyzeDevice(settings, buffer) })
  } catch (err) {
    useAnalysis.setState({ error: (err as Error).message })
  } finally {
    useAnalysis.setState({ loading: false })
  }
}

/** Single entry point for every app command: menu items, palette, shortcuts. */
export function runCommand(id: string): void {
  const s = useWorkspace.getState()
  const tab = activeTabOf(s)
  const pane = activePaneOf(s)
  const handle = paneHandle(pane?.id)
  const font = (n: number): void => s.setUi({ fontSize: Math.max(8, Math.min(28, n)) })

  switch (id) {
    case 'session.new':
      return s.setUi({ sessionDialog: { profile: null } })
    case 'session.local':
      return s.openProfile(localProfile())
    case 'session.quick':
      return document.getElementById('quick-connect')?.focus()
    case 'session.reconnect':
      return pane ? s.reconnect(pane.id) : undefined
    case 'session.duplicate':
      return s.duplicateActive()
    case 'palette.open':
      return s.setUi({ palette: true })

    case 'tab.close':
      return tab ? s.closeTab(tab.id) : undefined
    case 'tab.next':
      return s.cycleTab(1)
    case 'tab.prev':
      return s.cycleTab(-1)
    case 'tab.moveLeft':
    case 'tab.moveRight': {
      const i = s.tabs.findIndex((t) => t.id === s.activeTab)
      return s.moveTab(i, i + (id === 'tab.moveLeft' ? -1 : 1))
    }

    case 'pane.splitRight':
      return s.splitActive('row')
    case 'pane.splitDown':
      return s.splitActive('col')
    case 'pane.close':
      return pane ? s.closePane(pane.id) : undefined
    case 'pane.focusLeft':
      return s.focusDirection('left')
    case 'pane.focusRight':
      return s.focusDirection('right')
    case 'pane.focusUp':
      return s.focusDirection('up')
    case 'pane.focusDown':
      return s.focusDirection('down')
    case 'pane.zoom':
      return s.toggleZoom()

    case 'view.sidebar': {
      s.setUi({ sidebar: !s.ui.sidebar })
      return
    }
    case 'view.explorer':
      return s.toggleExplorer()
    case 'view.ai':
      return s.setUi({ ai: !s.ui.ai })
    case 'view.theme': {
      const dark = document.documentElement.getAttribute('data-theme') !== 'light'
      return s.setUi({ theme: dark ? 'light' : 'dark' })
    }

    case 'term.find':
      return s.setUi({ find: !s.ui.find })
    case 'term.clear':
      return handle?.clear()
    case 'term.fontUp':
      return font(s.ui.fontSize + 1)
    case 'term.fontDown':
      return font(s.ui.fontSize - 1)
    case 'term.fontReset':
      return font(13)
    case 'term.export': {
      if (!pane || !handle) return
      const name = `${pane.profile.name.replace(/\s+/g, '-').toLowerCase()}.txt`
      void window.api.files.saveText(name, handle.getBuffer())
      return
    }
    case 'term.scan':
      return quickScan()
    case 'term.analyze':
      return void analyze()

    case 'edit.selectAll': {
      const el = document.activeElement as HTMLElement | null
      const native =
        el &&
        (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA') &&
        !el.classList.contains('xterm-helper-textarea')
      if (native) (el as HTMLInputElement).select()
      else handle?.selectAll()
    }
  }
}
