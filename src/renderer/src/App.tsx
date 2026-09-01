import { useRef, useState } from 'react'
import { Bot } from 'lucide-react'
import Sidebar from '@renderer/components/Sidebar'
import TerminalWorkspace, {
  type TerminalWorkspaceHandle
} from '@renderer/components/TerminalWorkspace'
import AIChatPanel from '@renderer/components/AIChatPanel'
import { Button } from '@renderer/components/ui/button'
import netpetIcon from '@renderer/assets/netpet-icon.png'

export default function App(): React.JSX.Element {
  const [aiPanelOpen, setAiPanelOpen] = useState(false)
  const getBufferRef = useRef<() => string>(() => '')
  const workspaceRef = useRef<TerminalWorkspaceHandle | null>(null)

  return (
    <div className="flex h-screen w-screen flex-col overflow-hidden">
      <header className="flex h-9 shrink-0 items-center justify-between border-b border-border bg-sidebar px-3">
        <span className="flex items-center gap-2 text-xs font-semibold text-muted-foreground">
          <img src={netpetIcon} alt="" className="h-4 w-4" /> NetPet
        </span>
        <Button
          size="sm"
          variant={aiPanelOpen ? 'default' : 'ghost'}
          onClick={() => setAiPanelOpen((v) => !v)}
        >
          <Bot className="mr-1.5 h-3.5 w-3.5" /> AI Assistant
        </Button>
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
        />
      </div>
    </div>
  )
}
