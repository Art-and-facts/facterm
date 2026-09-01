import { clipboard, contextBridge, ipcRenderer } from 'electron'
import type {
  AiSettings,
  ChatMessage,
  DeviceAnalysis,
  SshProfile,
  TerminalClosedEvent,
  TerminalDataEvent
} from '../shared/types'

const api = {
  profiles: {
    list: (): Promise<SshProfile[]> => ipcRenderer.invoke('store:getProfiles'),
    save: (profile: SshProfile): Promise<SshProfile[]> =>
      ipcRenderer.invoke('store:saveProfile', profile),
    remove: (id: string): Promise<SshProfile[]> => ipcRenderer.invoke('store:deleteProfile', id)
  },
  ai: {
    getSettings: (): Promise<AiSettings | null> => ipcRenderer.invoke('store:getAiSettings'),
    saveSettings: (settings: AiSettings): Promise<void> =>
      ipcRenderer.invoke('store:saveAiSettings', settings),
    chat: (settings: AiSettings, messages: ChatMessage[], terminalContext: string): Promise<string> =>
      ipcRenderer.invoke('ai:chat', settings, messages, terminalContext),
    analyzeDevice: (settings: AiSettings, terminalContext: string): Promise<DeviceAnalysis> =>
      ipcRenderer.invoke('ai:analyzeDevice', settings, terminalContext)
  },
  terminal: {
    openLocal: (cols: number, rows: number): Promise<string> =>
      ipcRenderer.invoke('terminal:openLocal', cols, rows),
    openSsh: (profile: SshProfile, cols: number, rows: number): Promise<string> =>
      ipcRenderer.invoke('terminal:openSsh', profile, cols, rows),
    write: (sessionId: string, data: string): void =>
      ipcRenderer.send('terminal:write', sessionId, data),
    resize: (sessionId: string, cols: number, rows: number): void =>
      ipcRenderer.send('terminal:resize', sessionId, cols, rows),
    close: (sessionId: string): Promise<void> => ipcRenderer.invoke('terminal:close', sessionId),
    onData: (callback: (payload: TerminalDataEvent) => void) => {
      const listener = (_e: Electron.IpcRendererEvent, payload: TerminalDataEvent) =>
        callback(payload)
      ipcRenderer.on('terminal:data', listener)
      return () => ipcRenderer.removeListener('terminal:data', listener)
    },
    onClosed: (callback: (payload: TerminalClosedEvent) => void) => {
      const listener = (_e: Electron.IpcRendererEvent, payload: TerminalClosedEvent) =>
        callback(payload)
      ipcRenderer.on('terminal:closed', listener)
      return () => ipcRenderer.removeListener('terminal:closed', listener)
    }
  },
  dialog: {
    pickPrivateKey: (): Promise<string | null> => ipcRenderer.invoke('dialog:pickPrivateKey')
  },
  files: {
    saveText: (defaultFileName: string, content: string): Promise<boolean> =>
      ipcRenderer.invoke('files:saveText', defaultFileName, content)
  },
  clipboard: {
    // Uses Electron's native clipboard module (synchronous, no permission
    // prompt) rather than navigator.clipboard, which Electron doesn't grant
    // read access to by default — this is the reliable path for terminal
    // copy/paste.
    writeText: (text: string): void => clipboard.writeText(text),
    readText: (): string => clipboard.readText()
  }
}

contextBridge.exposeInMainWorld('api', api)

export type NetPetApi = typeof api
