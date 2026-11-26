import { useState } from 'react'
import {
  Bot,
  Columns2,
  Command,
  FolderTree,
  Highlighter,
  Maximize2,
  Moon,
  Plus,
  Rows2,
  Search,
  Sun,
  SquareTerminal,
  Zap
} from 'lucide-react'
import {
  parseQuickConnect,
  useActivePane,
  useActiveTab,
  useWorkspace
} from '@renderer/store/workspace'
import { localProfile } from '@renderer/store/workspace'
import { cn } from '@renderer/lib/utils'
import { leaves } from '@renderer/lib/layout'
import logo from '@renderer/assets/facterm-icon.png'

const isMac = window.api.platform === 'darwin'

export default function Toolbar(): React.JSX.Element {
  const ui = useWorkspace((s) => s.ui)
  const tab = useActiveTab()
  const pane = useActivePane()
  const { setUi, openProfile, splitActive, toggleExplorer, toggleZoom } = useWorkspace.getState()
  const [quick, setQuick] = useState('')
  const [bad, setBad] = useState(false)

  const dark =
    ui.theme === 'dark' ||
    (ui.theme === 'system' && !window.matchMedia('(prefers-color-scheme: light)').matches)
  const hasPane = !!pane
  const explorerCapable = !!pane && (pane.profile.type !== 'sim' || pane.profile.flavor !== 'cisco')

  return (
    <header
      className="app-drag flex h-9 shrink-0 items-center gap-1 border-b border-border bg-chrome px-2"
      style={{ paddingLeft: isMac ? 84 : 8 }}
    >
      <div className="mr-2 flex items-center gap-1.5">
        <img src={logo} alt="" className="h-4 w-4" />
        <span className="font-mono text-sm font-bold tracking-tight">facterm</span>
      </div>

      <TBtn
        label="Session"
        icon={<Plus className="h-3.5 w-3.5" />}
        title="New session… (saved SSH / local / simulated)"
        onClick={() => setUi({ sessionDialog: { profile: null } })}
      />
      <TBtn
        label="Local"
        icon={<SquareTerminal className="h-3.5 w-3.5" />}
        title="New local terminal"
        onClick={() => openProfile(localProfile())}
      />
      <Sep />
      <TBtn
        icon={<Columns2 className="h-3.5 w-3.5" />}
        title="Split right"
        disabled={!hasPane}
        onClick={() => splitActive('row')}
      />
      <TBtn
        icon={<Rows2 className="h-3.5 w-3.5" />}
        title="Split down"
        disabled={!hasPane}
        onClick={() => splitActive('col')}
      />
      <TBtn
        icon={<Maximize2 className="h-3.5 w-3.5" />}
        title="Maximize / restore pane"
        disabled={!tab || leaves(tab.root).length < 2}
        active={!!tab?.zoom}
        onClick={toggleZoom}
      />
      <Sep />
      <TBtn
        icon={<FolderTree className="h-3.5 w-3.5" />}
        title="File explorer"
        disabled={!explorerCapable}
        active={!!tab?.explorer && explorerCapable}
        onClick={toggleExplorer}
      />
      <TBtn
        icon={<Search className="h-3.5 w-3.5" />}
        title="Find in terminal"
        disabled={!hasPane}
        active={ui.find}
        onClick={() => setUi({ find: !ui.find })}
      />
      <TBtn
        icon={<Highlighter className="h-3.5 w-3.5" />}
        title="Colour IPs, errors and status words in output"
        active={ui.highlight}
        onClick={() => setUi({ highlight: !ui.highlight })}
      />

      <div className="mx-2 flex min-w-0 flex-1 justify-center">
        <form
          className="no-drag relative w-full max-w-md"
          onSubmit={(e) => {
            e.preventDefault()
            const profile = parseQuickConnect(quick)
            if (!profile) return setBad(true)
            setQuick('')
            openProfile(profile)
          }}
        >
          <Zap className="pointer-events-none absolute left-2 top-1/2 h-3 w-3 -translate-y-1/2 text-muted-foreground" />
          <input
            id="quick-connect"
            value={quick}
            spellCheck={false}
            onChange={(e) => (setQuick(e.target.value), setBad(false))}
            onKeyDown={(e) => e.key === 'Escape' && (e.currentTarget.blur(), setQuick(''))}
            placeholder="Quick connect:  user@host[:port]   (SSH)"
            className={cn(
              'h-6 w-full rounded-sm border bg-background pl-7 pr-2 font-mono text-xs outline-none placeholder:font-sans placeholder:text-muted-foreground/70 focus:border-primary',
              bad ? 'border-destructive' : 'border-border'
            )}
          />
        </form>
      </div>

      <TBtn
        icon={<Bot className="h-3.5 w-3.5" />}
        title="AI assistant"
        active={ui.ai}
        onClick={() => setUi({ ai: !ui.ai })}
      />
      <TBtn
        icon={dark ? <Sun className="h-3.5 w-3.5" /> : <Moon className="h-3.5 w-3.5" />}
        title={dark ? 'Switch to light theme' : 'Switch to dark theme'}
        onClick={() => setUi({ theme: dark ? 'light' : 'dark' })}
      />
      <TBtn
        icon={<Command className="h-3.5 w-3.5" />}
        title="Command palette"
        onClick={() => setUi({ palette: true })}
      />
    </header>
  )
}

function Sep(): React.JSX.Element {
  return <span className="mx-1 h-4 w-px bg-border" />
}

function TBtn({
  icon,
  label,
  title,
  onClick,
  disabled,
  active
}: {
  icon: React.ReactNode
  label?: string
  title: string
  onClick: () => void
  disabled?: boolean
  active?: boolean
}): React.JSX.Element {
  return (
    <button
      title={title}
      aria-label={label ?? title}
      disabled={disabled}
      onClick={onClick}
      className={cn(
        'flex h-6 items-center gap-1 rounded-sm px-1.5 text-xs disabled:opacity-35',
        active
          ? 'bg-primary/25 text-foreground'
          : 'text-muted-foreground hover:bg-accent hover:text-foreground disabled:hover:bg-transparent'
      )}
    >
      {icon}
      {label}
    </button>
  )
}
