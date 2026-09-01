import { useEffect, useState } from 'react'
import { Bot, Send, Settings, ShieldCheck, X } from 'lucide-react'
import { Button } from '@renderer/components/ui/button'
import { Input } from '@renderer/components/ui/input'
import { Label } from '@renderer/components/ui/label'
import { Dialog, DialogContent, DialogTitle } from '@renderer/components/ui/dialog'
import type { AiProvider, AiSettings, ChatMessage } from '../../../shared/types'

interface AIChatPanelProps {
  open: boolean
  onClose: () => void
  getTerminalBuffer: () => string
}

const DEFAULT_MODELS: Record<AiProvider, string> = {
  openai: 'gpt-4o-mini',
  anthropic: 'claude-sonnet-5'
}

export default function AIChatPanel({
  open,
  onClose,
  getTerminalBuffer
}: AIChatPanelProps): React.JSX.Element | null {
  const [settings, setSettings] = useState<AiSettings | null>(null)
  const [settingsOpen, setSettingsOpen] = useState(false)
  const [messages, setMessages] = useState<ChatMessage[]>([])
  const [input, setInput] = useState('')
  const [sending, setSending] = useState(false)

  useEffect(() => {
    window.api.ai.getSettings().then(setSettings)
  }, [])

  async function handleSend(): Promise<void> {
    if (!input.trim() || !settings || sending) return
    const nextMessages: ChatMessage[] = [...messages, { role: 'user', content: input }]
    setMessages(nextMessages)
    setInput('')
    setSending(true)
    try {
      const reply = await window.api.ai.chat(settings, nextMessages, getTerminalBuffer())
      setMessages([...nextMessages, { role: 'assistant', content: reply }])
    } catch (err) {
      setMessages([
        ...nextMessages,
        { role: 'assistant', content: `⚠️ ${(err as Error).message}` }
      ])
    } finally {
      setSending(false)
    }
  }

  if (!open) return null

  return (
    <aside className="flex h-full w-96 flex-col border-l border-border bg-sidebar">
      <div className="flex items-center justify-between border-b border-border px-3 py-3">
        <span className="flex items-center gap-2 text-sm font-semibold">
          <Bot className="h-4 w-4 text-primary" /> AI Assistant
        </span>
        <div className="flex items-center gap-1">
          <Button size="icon" variant="ghost" onClick={() => setSettingsOpen(true)}>
            <Settings className="h-4 w-4" />
          </Button>
          <Button size="icon" variant="ghost" onClick={onClose}>
            <X className="h-4 w-4" />
          </Button>
        </div>
      </div>

      <div className="flex items-center gap-1.5 border-b border-border bg-primary/5 px-3 py-2 text-[11px] text-muted-foreground">
        <ShieldCheck className="h-3.5 w-3.5 text-primary" />
        Terminal context is redacted (IPs, passwords, keys) before it leaves your device.
      </div>

      {!settings ? (
        <div className="flex flex-1 flex-col items-center justify-center gap-2 p-6 text-center">
          <p className="text-sm text-muted-foreground">
            Add your own OpenAI or Anthropic API key to enable the assistant.
          </p>
          <Button onClick={() => setSettingsOpen(true)}>Configure AI Provider</Button>
        </div>
      ) : (
        <>
          <div className="flex-1 space-y-3 overflow-y-auto p-3">
            {messages.map((m, i) => (
              <div
                key={i}
                className={`max-w-[90%] rounded-lg px-3 py-2 text-sm ${
                  m.role === 'user'
                    ? 'ml-auto bg-primary/15 text-foreground'
                    : 'bg-accent text-foreground'
                }`}
              >
                {m.content}
              </div>
            ))}
          </div>
          <div className="flex items-center gap-2 border-t border-border p-3">
            <Input
              value={input}
              onChange={(e) => setInput(e.target.value)}
              onKeyDown={(e) => e.key === 'Enter' && handleSend()}
              placeholder="Ask about the current session..."
              disabled={sending}
            />
            <Button size="icon" onClick={handleSend} disabled={sending}>
              <Send className="h-4 w-4" />
            </Button>
          </div>
        </>
      )}

      <AiSettingsDialog
        open={settingsOpen}
        onOpenChange={setSettingsOpen}
        initial={settings}
        onSaved={setSettings}
      />
    </aside>
  )
}

function AiSettingsDialog({
  open,
  onOpenChange,
  initial,
  onSaved
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
  initial: AiSettings | null
  onSaved: (settings: AiSettings) => void
}): React.JSX.Element {
  const [provider, setProvider] = useState<AiProvider>(initial?.provider ?? 'anthropic')
  const [apiKey, setApiKey] = useState(initial?.apiKey ?? '')
  const [model, setModel] = useState(initial?.model ?? DEFAULT_MODELS[provider])

  async function handleSave(): Promise<void> {
    if (!apiKey.trim()) return
    const settings: AiSettings = { provider, apiKey, model: model || DEFAULT_MODELS[provider] }
    await window.api.ai.saveSettings(settings)
    onSaved(settings)
    onOpenChange(false)
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent>
        <DialogTitle className="text-sm font-semibold">Bring Your Own AI</DialogTitle>
        <p className="mb-4 text-xs text-muted-foreground">
          Your API key is encrypted and stored only on this device.
        </p>
        <div className="space-y-3">
          <div className="space-y-1">
            <Label>Provider</Label>
            <div className="flex gap-2">
              {(['anthropic', 'openai'] as AiProvider[]).map((p) => (
                <Button
                  key={p}
                  type="button"
                  size="sm"
                  variant={provider === p ? 'default' : 'outline'}
                  onClick={() => {
                    setProvider(p)
                    setModel(DEFAULT_MODELS[p])
                  }}
                >
                  {p === 'openai' ? 'OpenAI' : 'Anthropic'}
                </Button>
              ))}
            </div>
          </div>
          <div className="space-y-1">
            <Label htmlFor="apiKey">API key</Label>
            <Input
              id="apiKey"
              type="password"
              value={apiKey}
              onChange={(e) => setApiKey(e.target.value)}
              placeholder="sk-..."
            />
          </div>
          <div className="space-y-1">
            <Label htmlFor="model">Model</Label>
            <Input id="model" value={model} onChange={(e) => setModel(e.target.value)} />
          </div>
          <Button className="w-full" onClick={handleSave}>
            Save
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  )
}
