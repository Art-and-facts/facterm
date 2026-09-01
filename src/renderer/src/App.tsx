import { useRef, useState } from 'react'
import { Settings2 } from 'lucide-react'
import Sidebar from '@renderer/components/Sidebar'
import TerminalWorkspace, {
  type TerminalWorkspaceHandle
} from '@renderer/components/TerminalWorkspace'
import AIChatPanel from '@renderer/components/AIChatPanel'
import ThemeToggle from '@renderer/components/ThemeToggle'
import { Button } from '@renderer/components/ui/button'
import netpetIcon from '@renderer/assets/netpet-icon.png'

export default function App(): React.JSX.Element {
  const [aiPanelOpen, setAiPanelOpen] = useState(false)
  const getBufferRef = useRef<() => string>(() => '')
  const workspaceRef = useRef<TerminalWorkspaceHandle | null>(null)

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden">
      <header className="flex h-10 shrink-0 items-center justify-between border-b border-border bg-sidebar px-3">
        <span className="flex items-center gap-2">
          <img src={netpetIcon} alt="" className="h-[18px] w-[18px]" />
          <span className="font-display text-[13px] font-semibold tracking-tight text-foreground">
            NetPet
          </span>
        </span>
        <div className="flex items-center gap-1">
          <ThemeToggle />
          <Button
            size="icon"
            variant={aiPanelOpen ? 'default' : 'ghost'}
            className="h-7 w-7"
            onClick={() => setAiPanelOpen((v) => !v)}
            title="AI panel"
          >
            <Settings2 className="h-3.5 w-3.5" />
          </Button>
        </div>
      </header>

      <div className="flex min-h-0 flex-1">
        <Sidebar onSelectProfile={(profile) => workspaceRef.current?.openSsh(profile)} />

        <main className="min-w-0 flex-1 bg-background">
          <TerminalWorkspace
            registerOpeners={(handle) => {
              workspaceRef.current = handle
            }}
            onActiveBufferChange={(getBuffer) => {
              getBufferRef.current = getBuffer
            }}
          />
        </main>

        <AIChatPanel
          open={aiPanelOpen}
          onClose={() => setAiPanelOpen(false)}
          getTerminalBuffer={() => getBufferRef.current()}
          onInsertCommand={(text) => workspaceRef.current?.sendToActive(text)}
        />
      </div>
    </div>
  )
}
