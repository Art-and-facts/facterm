import { useEffect, useState } from 'react'
import { AlertTriangle, Bot, Send, Settings, ShieldCheck, X } from 'lucide-react'
import { Button } from '@renderer/components/ui/button'
import { Input } from '@renderer/components/ui/input'
import { Label } from '@renderer/components/ui/label'
import { Dialog, DialogContent, DialogTitle } from '@renderer/components/ui/dialog'
import MarkdownMessage from '@renderer/components/MarkdownMessage'
import { cn } from '@renderer/lib/utils'
import type { AiProvider, AiSettings, ChatMessage } from '../../../shared/types'

interface AIChatPanelProps {
  open: boolean
  onClose: () => void
  getTerminalBuffer: () => string
  onInsertCommand: (text: string) => void
}

interface DisplayMessage extends ChatMessage {
  error?: boolean
}

const DEFAULT_MODELS: Record<AiProvider, string> = {
  openai: 'gpt-4o-mini',
  anthropic: 'claude-sonnet-5',
  gemini: 'gemini-2.5-flash',
  local: ''
}

const PROVIDER_LABELS: Record<AiProvider, string> = {
  anthropic: 'Anthropic',
  openai: 'OpenAI',
  gemini: 'Gemini',
  local: 'Local'
}

const MODEL_EXAMPLES: Record<AiProvider, string> = {
  openai: 'e.g. gpt-4o-mini, gpt-4.1',
  anthropic: 'e.g. claude-sonnet-5, claude-haiku-4-5',
  gemini: 'e.g. gemini-2.5-flash, gemini-2.5-pro',
  local: 'The model name exactly as your server exposes it, e.g. llama3.1'
}

const DEFAULT_BASE_URL = 'http://localhost:11434/v1'

export default function AIChatPanel({
  open,
  onClose,
  getTerminalBuffer,
  onInsertCommand
}: AIChatPanelProps): React.JSX.Element | null {
  const [settings, setSettings] = useState<AiSettings | null>(null)
  const [settingsOpen, setSettingsOpen] = useState(false)
  const [messages, setMessages] = useState<DisplayMessage[]>([])
  const [input, setInput] = useState('')
  const [sending, setSending] = useState(false)

  useEffect(() => {
    window.api.ai.getSettings().then(setSettings)
  }, [])

  async function handleSend(): Promise<void> {
    if (!input.trim() || !settings || sending) return
    const nextMessages: DisplayMessage[] = [...messages, { role: 'user', content: input }]
    setMessages(nextMessages)
    setInput('')
    setSending(true)
    try {
      // Error notices are UI-only — the model never said them, so they're
      // dropped before being replayed back as conversation history.
      const history = nextMessages.filter((m) => !m.error).map(({ role, content }) => ({ role, content }))
      const reply = await window.api.ai.chat(settings, history, getTerminalBuffer())
      setMessages([...nextMessages, { role: 'assistant', content: reply }])
    } catch (err) {
      setMessages([
        ...nextMessages,
        { role: 'assistant', content: (err as Error).message, error: true }
      ])
    } finally {
      setSending(false)
    }
  }

  if (!open) return null

  return (
    <aside className="flex h-full w-96 flex-col border-l border-border bg-sidebar">
      <div className="flex items-center justify-between border-b border-border px-3 py-3">
        <span className="flex items-center gap-2">
          <Bot className="h-4 w-4 text-primary" aria-hidden />
          <span className="sr-only">AI panel</span>
        </span>
        <div className="flex items-center gap-1">
          <Button size="icon" variant="ghost" onClick={() => setSettingsOpen(true)} title="AI settings">
            <Settings className="h-4 w-4" />
          </Button>
          <Button size="icon" variant="ghost" onClick={onClose} title="Close">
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
            Add your own OpenAI, Anthropic, or Gemini key — or point at a local model — to get started.
          </p>
          <Button onClick={() => setSettingsOpen(true)}>Configure AI Provider</Button>
        </div>
      ) : (
        <>
          <div className="flex-1 space-y-3 overflow-y-auto p-3">
            {messages.map((m, i) =>
              m.error ? (
                <div
                  key={i}
                  className="flex items-start gap-2 rounded-lg border border-destructive/30 bg-destructive/10 px-3 py-2 text-sm text-destructive"
                >
                  <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
                  <span>{m.content}</span>
                </div>
              ) : (
                <div
                  key={i}
                  className={cn(
                    'max-w-[90%] rounded-lg px-3 py-2',
                    m.role === 'user'
                      ? 'ml-auto bg-primary/15 text-foreground'
                      : 'bg-accent text-foreground'
                  )}
                >
                  {m.role === 'assistant' ? (
                    <MarkdownMessage content={m.content} onInsertCommand={onInsertCommand} />
                  ) : (
                    <p className="text-sm leading-relaxed">{m.content}</p>
                  )}
                </div>
              )
            )}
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
  const [baseUrl, setBaseUrl] = useState(initial?.baseUrl ?? DEFAULT_BASE_URL)

  const isLocal = provider === 'local'
  const canSave = isLocal ? baseUrl.trim().length > 0 && model.trim().length > 0 : apiKey.trim().length > 0

  async function handleSave(): Promise<void> {
    if (!canSave) return
    const settings: AiSettings = {
      provider,
      apiKey,
      model: model || DEFAULT_MODELS[provider],
      ...(isLocal ? { baseUrl: baseUrl.trim() } : {})
    }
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
            <div className="flex flex-wrap gap-2">
              {(['anthropic', 'openai', 'gemini', 'local'] as AiProvider[]).map((p) => (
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
                  {PROVIDER_LABELS[p]}
                </Button>
              ))}
            </div>
          </div>

          {isLocal && (
            <div className="space-y-1">
              <Label htmlFor="baseUrl">Base URL</Label>
              <Input
                id="baseUrl"
                className="font-mono"
                value={baseUrl}
                onChange={(e) => setBaseUrl(e.target.value)}
                placeholder={DEFAULT_BASE_URL}
              />
              <p className="text-[11px] text-muted-foreground">
                Any OpenAI-compatible server: Ollama, LM Studio, llama.cpp, vLLM...
              </p>
            </div>
          )}

          <div className="space-y-1">
            <Label htmlFor="apiKey">{isLocal ? 'API key (optional)' : 'API key'}</Label>
            <Input
              id="apiKey"
              type="password"
              className="font-mono"
              value={apiKey}
              onChange={(e) => setApiKey(e.target.value)}
              placeholder={isLocal ? 'Leave blank if your server needs none' : provider === 'gemini' ? 'AIza...' : 'sk-...'}
            />
          </div>
          <div className="space-y-1">
            <Label htmlFor="model">Model</Label>
            <Input
              id="model"
              className="font-mono"
              value={model}
              onChange={(e) => setModel(e.target.value)}
            />
            <p className="text-[11px] text-muted-foreground">{MODEL_EXAMPLES[provider]}</p>
          </div>
          <Button className="w-full" onClick={handleSave} disabled={!canSave}>
            Save
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  )
}
