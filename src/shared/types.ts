/**
 * - `ssh`   a real SSH connection (ssh2) with a real SFTP subsystem.
 * - `local` a real shell on this machine (node-pty).
 * - `sim`   a SIMULATED device: an in-process shell + virtual filesystem.
 *           Nothing leaves the machine. Always labelled "SIM" in the UI.
 */
export type SessionType = 'ssh' | 'local' | 'sim'
export type SimFlavor = 'linux' | 'cisco'
export type AuthMethod = 'password' | 'privateKey' | 'agent'

export interface SessionProfile {
  id: string
  name: string
  type: SessionType
  /** Slash-separated folder path, e.g. "Production/EU". Empty string = root. */
  folder: string
  host: string
  port: number
  username: string
  authMethod: AuthMethod
  password?: string
  privateKeyPath?: string
  passphrase?: string
  /** Only for `sim` sessions. */
  flavor?: SimFlavor
  /** Optional tag colour (a key of TAG_COLORS) shown on tabs and the sidebar. */
  color?: string
}

export const TAG_COLORS: Record<string, string> = {
  red: '#c0504d',
  amber: '#c38a2e',
  green: '#4f9a6a',
  blue: '#4a8fd6',
  violet: '#8a74c9',
  gray: '#7b828c'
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

export interface TerminalDataEvent {
  sessionId: string
  data: string
}

export type SessionStatus = 'connecting' | 'connected' | 'closed' | 'error'

export interface TerminalStatusEvent {
  sessionId: string
  status: SessionStatus
  error?: string
}

/** Describes what the file explorer can do for a live session. */
export interface FsInfo {
  available: boolean
  /** Shown in the explorer header: SFTP (real), LOCAL (real), SIM (virtual). */
  label: 'SFTP' | 'LOCAL' | 'SIM'
  simulated: boolean
  sep: '/' | '\\'
  home: string
}

export interface FileEntry {
  name: string
  type: 'dir' | 'file'
  /** True when the entry is a symlink (type reflects what it resolves to). */
  link: boolean
  size: number
  /** Epoch milliseconds. */
  mtime: number
  /** ls-style, e.g. "drwxr-xr-x". */
  mode: string
  owner: string
}

export interface TransferEvent {
  id: string
  sessionId: string
  name: string
  direction: 'up' | 'down'
  transferred: number
  total: number
  state: 'active' | 'done' | 'error'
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
