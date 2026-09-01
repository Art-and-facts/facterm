export interface SshProfile {
  id: string
  name: string
  host: string
  port: number
  username: string
  authMethod: 'password' | 'privateKey'
  password?: string
  privateKeyPath?: string
  passphrase?: string
}

export type AiProvider = 'openai' | 'anthropic' | 'gemini' | 'local'

export interface AiSettings {
  provider: AiProvider
  apiKey: string
  model: string
  /** Base URL for an OpenAI-compatible local server (Ollama, LM Studio, llama.cpp, vLLM...). Only used when provider is 'local'. */
  baseUrl?: string
}

export interface ChatMessage {
  role: 'user' | 'assistant' | 'system'
  content: string
}

export type SessionKind = 'local' | 'ssh'

export interface TerminalDataEvent {
  sessionId: string
  data: string
}

export interface TerminalClosedEvent {
  sessionId: string
  error?: string
}

export type InterfaceStatus = 'up' | 'down' | 'admin-down' | 'unknown'

export interface DeviceInterface {
  name: string
  status: InterfaceStatus
  ipAddress: string | null
  description: string | null
}

export interface DeviceNeighbor {
  localPort: string
  remoteDevice: string
  remotePort: string
}

export interface DeviceAnalysis {
  vendor: string
  model: string
  osVersion: string
  hostname: string
  interfaces: DeviceInterface[]
  neighbors: DeviceNeighbor[]
  notes: string[]
}
