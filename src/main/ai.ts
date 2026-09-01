import type { AiSettings, ChatMessage, DeviceAnalysis, DeviceInterface, DeviceNeighbor } from '../shared/types'
import { obfuscateTerminalBuffer } from '../shared/obfuscate'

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
      'The following is sanitized terminal output for context (secrets and public IPs are already redacted):\n\n' +
      safeContext
  }

  if (settings.provider === 'openai') {
    return callOpenAi(settings, [systemMessage, ...messages])
  }
  return callAnthropic(settings, systemMessage, messages)
}

const ANALYSIS_INSTRUCTIONS = `You are a network engineering assistant that extracts structured facts from raw device terminal output (e.g. "show version", "show interfaces", "show ip interface brief", "show cdp/lldp neighbors" and similar commands across Cisco IOS/IOS-XE/NX-OS, Juniper JunOS, Arista EOS, MikroTik RouterOS, HP/Aruba, Fortinet, etc).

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

  const raw =
    settings.provider === 'openai'
      ? await callOpenAi(settings, [systemMessage, ...messages], 2048)
      : await callAnthropic(settings, systemMessage, messages, 2048)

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
  const res = await fetch('https://api.openai.com/v1/chat/completions', {
    method: 'POST',
    headers: {
      'Content-Type': 'application/json',
      Authorization: `Bearer ${settings.apiKey}`
    },
    body: JSON.stringify({
      model: settings.model || 'gpt-4o-mini',
      messages,
      max_tokens: maxTokens
    })
  })
  if (!res.ok) throw new Error(`OpenAI error ${res.status}: ${await res.text()}`)
  const json = await res.json()
  return json.choices?.[0]?.message?.content ?? ''
}

async function callAnthropic(
  settings: AiSettings,
  systemMessage: ChatMessage,
  messages: ChatMessage[],
  maxTokens = 1024
): Promise<string> {
  const res = await fetch('https://api.anthropic.com/v1/messages', {
    method: 'POST',
    headers: {
      'Content-Type': 'application/json',
      'x-api-key': settings.apiKey,
      'anthropic-version': '2023-06-01'
    },
    body: JSON.stringify({
      model: settings.model || 'claude-sonnet-5',
      max_tokens: maxTokens,
      system: systemMessage.content,
      messages: messages.map((m) => ({ role: m.role, content: m.content }))
    })
  })
  if (!res.ok) throw new Error(`Anthropic error ${res.status}: ${await res.text()}`)
  const json = await res.json()
  return json.content?.[0]?.text ?? ''
}
