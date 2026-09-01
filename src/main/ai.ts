import type {
  AiProvider,
  AiSettings,
  ChatMessage,
  DeviceAnalysis,
  DeviceInterface,
  DeviceNeighbor
} from '../shared/types'
import { obfuscateTerminalBuffer } from '../shared/obfuscate'

const PROVIDER_LABELS: Record<AiProvider, string> = {
  openai: 'OpenAI',
  anthropic: 'Anthropic',
  gemini: 'Gemini',
  local: 'the local endpoint'
}

/**
 * Providers each wrap errors in a slightly different JSON shape, but a
 * clear, specific message (bad key vs. unknown model vs. rate limit) saves
 * a support round-trip far more often than the raw response body does.
 */
function friendlyApiError(
  provider: AiProvider,
  model: string,
  status: number,
  bodyText: string
): Error {
  const label = PROVIDER_LABELS[provider]
  let apiMessage: string | undefined
  try {
    const parsed = JSON.parse(bodyText)
    apiMessage = parsed?.error?.message ?? parsed?.message
  } catch {
    // Body wasn't JSON — fall through with no parsed message.
  }

  if (status === 401 || status === 403 || (apiMessage && /api key/i.test(apiMessage))) {
    return new Error(
      provider === 'local'
        ? `The local server rejected the request (${status}). It may require an API key/token — check its settings.`
        : `Invalid API key for ${label}. Check the key in AI settings.`
    )
  }
  if (status === 404 || (apiMessage && /model/i.test(apiMessage))) {
    return new Error(`Model "${model}" wasn't found on ${label}. Check the model name in AI settings.`)
  }
  if (status === 429) {
    return new Error(`${label} rate limit reached. Wait a moment and try again.`)
  }
  if (status >= 500) {
    return new Error(`${label} is having issues right now. Try again shortly.`)
  }
  return new Error(`${label} error (${status}): ${apiMessage ?? bodyText}`)
}

/**
 * Wraps fetch with two layers of translation: a network-level failure
 * (offline, DNS, connection refused — the last one especially common when
 * a local model server just isn't running) and an HTTP-level failure both
 * become a message someone can actually act on instead of a raw exception
 * or JSON blob.
 */
async function fetchOrThrow(
  url: string,
  init: RequestInit,
  provider: AiProvider,
  model: string,
  baseUrl?: string
): Promise<Response> {
  let res: Response
  try {
    res = await fetch(url, init)
  } catch {
    throw new Error(
      provider === 'local'
        ? `Couldn't reach the local server at ${baseUrl}. Make sure it's running and the base URL is correct.`
        : `Couldn't reach ${PROVIDER_LABELS[provider]}. Check your internet connection.`
    )
  }
  if (!res.ok) throw friendlyApiError(provider, model, res.status, await res.text())
  return res
}

/**
 * All outbound context is obfuscated here, in the main process, right
 * before it leaves the app — never in the renderer, so there is no code
 * path that can accidentally skip it before a network call is made.
 */
export async function sendChat(
  settings: AiSettings,
  messages: ChatMessage[],
  terminalContext: string
): Promise<string> {
  const safeContext = obfuscateTerminalBuffer(terminalContext)
  const systemMessage: ChatMessage = {
    role: 'system',
    content:
      'You are a helpful, ethical network engineering assistant embedded in a terminal app. ' +
      'Infer the device vendor and OS from the terminal context below when you can (Cisco IOS/IOS-XE/NX-OS, Juniper JunOS, Huawei VRP, Arista EOS, MikroTik RouterOS, Fortinet, HP/Aruba, etc). ' +
      "When the user asks how to do something or what to run, answer with the exact CLI command(s) for that vendor in a fenced code block plus a short explanation — the UI lets them send it straight to the terminal's prompt with one click, so give a real, runnable command rather than a vague description. " +
      "If the vendor is unclear or you're not confident in the syntax, say so instead of guessing. Never invent command output you have not actually been shown. " +
      'The following is sanitized terminal output for context (secrets and public IPs are already redacted):\n\n' +
      safeContext
  }

  return callModel(settings, systemMessage, messages)
}

function callModel(
  settings: AiSettings,
  systemMessage: ChatMessage,
  messages: ChatMessage[],
  maxTokens = 1024
): Promise<string> {
  if (settings.provider === 'openai') return callOpenAi(settings, [systemMessage, ...messages], maxTokens)
  if (settings.provider === 'gemini') return callGemini(settings, systemMessage, messages, maxTokens)
  if (settings.provider === 'local') return callLocal(settings, [systemMessage, ...messages], maxTokens)
  return callAnthropic(settings, systemMessage, messages, maxTokens)
}

const ANALYSIS_INSTRUCTIONS = `You are a network engineering assistant that extracts structured facts from raw device terminal output (e.g. "show version", "show interfaces", "show ip interface brief", "show cdp/lldp neighbors" and similar commands across Cisco IOS/IOS-XE/NX-OS, Juniper JunOS, Huawei VRP, Arista EOS, MikroTik RouterOS, HP/Aruba, Fortinet, etc).

Respond with ONLY a single raw JSON object (no markdown code fences, no commentary before or after) matching exactly this shape:
{
  "vendor": string,
  "model": string,
  "osVersion": string,
  "hostname": string,
  "interfaces": [{ "name": string, "status": "up" | "down" | "admin-down" | "unknown", "ipAddress": string | null, "description": string | null }],
  "neighbors": [{ "localPort": string, "remoteDevice": string, "remotePort": string }],
  "notes": string[]
}

Rules:
- Only report facts actually present in the provided text. Use "unknown"/"" for a string field or [] for an array when the information isn't present — never invent data.
- "notes" is a short list of noteworthy observations for a network engineer (e.g. interfaces down, high error counters, EOL software) — omit if nothing stands out.
- IP addresses and other sensitive values may already be redacted (e.g. [REDACTED_IP]) — pass those placeholders through as-is rather than guessing a real value.`

/**
 * Asks the configured AI provider to turn raw device output into a
 * structured summary (vendor/model/OS, interface table, CDP/LLDP
 * neighbors) that the UI can render as a table and topology diagram.
 * The same obfuscation path as sendChat() is used before anything leaves
 * the device.
 */
export async function analyzeDevice(
  settings: AiSettings,
  terminalContext: string
): Promise<DeviceAnalysis> {
  const safeContext = obfuscateTerminalBuffer(terminalContext)
  const systemMessage: ChatMessage = { role: 'system', content: ANALYSIS_INSTRUCTIONS }
  const messages: ChatMessage[] = [
    {
      role: 'user',
      content: `Terminal output to analyze:\n\n${safeContext}`
    }
  ]

  const raw = await callModel(settings, systemMessage, messages, 2048)

  return parseDeviceAnalysis(raw)
}

function parseDeviceAnalysis(raw: string): DeviceAnalysis {
  const jsonText = extractJsonObject(raw)
  let parsed: Record<string, unknown>
  try {
    parsed = JSON.parse(jsonText)
  } catch {
    throw new Error('The AI response was not valid JSON. Try again.')
  }

  const interfaces: DeviceInterface[] = Array.isArray(parsed.interfaces)
    ? parsed.interfaces.map((i: Record<string, unknown>) => ({
        name: String(i.name ?? 'unknown'),
        status: (['up', 'down', 'admin-down'].includes(String(i.status))
          ? i.status
          : 'unknown') as DeviceInterface['status'],
        ipAddress: i.ipAddress ? String(i.ipAddress) : null,
        description: i.description ? String(i.description) : null
      }))
    : []

  const neighbors: DeviceNeighbor[] = Array.isArray(parsed.neighbors)
    ? parsed.neighbors.map((n: Record<string, unknown>) => ({
        localPort: String(n.localPort ?? ''),
        remoteDevice: String(n.remoteDevice ?? 'unknown'),
        remotePort: String(n.remotePort ?? '')
      }))
    : []

  return {
    vendor: String(parsed.vendor ?? 'unknown'),
    model: String(parsed.model ?? 'unknown'),
    osVersion: String(parsed.osVersion ?? 'unknown'),
    hostname: String(parsed.hostname ?? 'unknown'),
    interfaces,
    neighbors,
    notes: Array.isArray(parsed.notes) ? parsed.notes.map(String) : []
  }
}

function extractJsonObject(text: string): string {
  const fenced = text.match(/```(?:json)?\s*([\s\S]*?)```/i)
  const candidate = fenced ? fenced[1] : text
  const start = candidate.indexOf('{')
  const end = candidate.lastIndexOf('}')
  if (start === -1 || end === -1) return candidate.trim()
  return candidate.slice(start, end + 1)
}

async function callOpenAi(
  settings: AiSettings,
  messages: ChatMessage[],
  maxTokens = 1024
): Promise<string> {
  const model = settings.model || 'gpt-4o-mini'
  const res = await fetchOrThrow(
    'https://api.openai.com/v1/chat/completions',
    {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
        Authorization: `Bearer ${settings.apiKey}`
      },
      body: JSON.stringify({ model, messages, max_tokens: maxTokens })
    },
    'openai',
    model
  )
  const json = await res.json()
  return json.choices?.[0]?.message?.content ?? ''
}

/**
 * Any OpenAI-compatible local inference server — Ollama, LM Studio,
 * llama.cpp's server, vLLM, text-generation-webui — speaks this same
 * /chat/completions shape, so one code path covers all of them. The API
 * key is optional since most local servers don't require auth.
 */
async function callLocal(
  settings: AiSettings,
  messages: ChatMessage[],
  maxTokens = 1024
): Promise<string> {
  const baseUrl = (settings.baseUrl || 'http://localhost:11434/v1').replace(/\/+$/, '')
  const res = await fetchOrThrow(
    `${baseUrl}/chat/completions`,
    {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
        ...(settings.apiKey ? { Authorization: `Bearer ${settings.apiKey}` } : {})
      },
      body: JSON.stringify({ model: settings.model, messages, max_tokens: maxTokens })
    },
    'local',
    settings.model || '(none set)',
    baseUrl
  )
  const json = await res.json()
  return json.choices?.[0]?.message?.content ?? ''
}

async function callAnthropic(
  settings: AiSettings,
  systemMessage: ChatMessage,
  messages: ChatMessage[],
  maxTokens = 1024
): Promise<string> {
  const model = settings.model || 'claude-sonnet-5'
  const res = await fetchOrThrow(
    'https://api.anthropic.com/v1/messages',
    {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
        'x-api-key': settings.apiKey,
        'anthropic-version': '2023-06-01'
      },
      body: JSON.stringify({
        model,
        max_tokens: maxTokens,
        system: systemMessage.content,
        messages: messages.map((m) => ({ role: m.role, content: m.content }))
      })
    },
    'anthropic',
    model
  )
  const json = await res.json()
  return json.content?.[0]?.text ?? ''
}

async function callGemini(
  settings: AiSettings,
  systemMessage: ChatMessage,
  messages: ChatMessage[],
  maxTokens = 1024
): Promise<string> {
  const model = settings.model || 'gemini-2.5-flash'
  const res = await fetchOrThrow(
    `https://generativelanguage.googleapis.com/v1beta/models/${model}:generateContent?key=${settings.apiKey}`,
    {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        systemInstruction: { parts: [{ text: systemMessage.content }] },
        contents: messages.map((m) => ({
          role: m.role === 'assistant' ? 'model' : 'user',
          parts: [{ text: m.content }]
        })),
        generationConfig: { maxOutputTokens: maxTokens }
      })
    },
    'gemini',
    model
  )
  const json = await res.json()
  return json.candidates?.[0]?.content?.parts?.map((p: { text?: string }) => p.text ?? '').join('') ?? ''
}
