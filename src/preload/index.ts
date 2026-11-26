import { contextBridge, ipcRenderer, webUtils } from 'electron'
import type {
  AiSettings,
  ChatMessage,
  DeviceAnalysis,
  FileEntry,
  FsInfo,
  SessionProfile,
  TerminalDataEvent,
  TerminalStatusEvent,
  TransferEvent
} from '../shared/types'

/** Strips Electron's "Error invoking remote method ..." wrapper from main-process errors. */
async function invoke<T>(channel: string, ...args: unknown[]): Promise<T> {
  try {
    return (await ipcRenderer.invoke(channel, ...args)) as T
  } catch (err) {
    const message = (err as Error).message.replace(
      /^Error invoking remote method '[^']+': (Error: )?/,
      ''
    )
    throw new Error(message)
  }
}

function subscribe<T>(channel: string, callback: (payload: T) => void): () => void {
  const listener = (_e: Electron.IpcRendererEvent, payload: T): void => callback(payload)
  ipcRenderer.on(channel, listener)
  return () => ipcRenderer.removeListener(channel, listener)
}

const api = {
  platform: process.platform,
  library: {
    get: () => invoke<{ profiles: SessionProfile[]; folders: string[] }>('store:getLibrary'),
    set: (library: { profiles: SessionProfile[]; folders: string[] }) =>
      invoke<void>('store:setLibrary', library)
  },
  ai: {
    getSettings: () => invoke<AiSettings | null>('store:getAiSettings'),
    saveSettings: (settings: AiSettings) => invoke<void>('store:saveAiSettings', settings),
    chat: (settings: AiSettings, messages: ChatMessage[], terminalContext: string) =>
      invoke<string>('ai:chat', settings, messages, terminalContext),
    analyzeDevice: (settings: AiSettings, terminalContext: string) =>
      invoke<DeviceAnalysis>('ai:analyzeDevice', settings, terminalContext)
  },
  terminal: {
    /** The renderer picks the id so it can subscribe before any output arrives. */
    open: (sessionId: string, profile: SessionProfile, cols: number, rows: number) =>
      invoke<void>('terminal:open', sessionId, profile, cols, rows),
    write: (sessionId: string, data: string): void =>
      ipcRenderer.send('terminal:write', sessionId, data),
    resize: (sessionId: string, cols: number, rows: number): void =>
      ipcRenderer.send('terminal:resize', sessionId, cols, rows),
    close: (sessionId: string) => invoke<void>('terminal:close', sessionId),
    onData: (cb: (e: TerminalDataEvent) => void) => subscribe('terminal:data', cb),
    onStatus: (cb: (e: TerminalStatusEvent) => void) => subscribe('terminal:status', cb)
  },
  fs: {
    info: (id: string) => invoke<FsInfo | null>('fs:info', id),
    list: (id: string, path: string) => invoke<FileEntry[]>('fs:list', id, path),
    mkdir: (id: string, path: string) => invoke<void>('fs:mkdir', id, path),
    rename: (id: string, from: string, to: string) => invoke<void>('fs:rename', id, from, to),
    remove: (id: string, paths: string[]) => invoke<void>('fs:remove', id, paths),
    download: (id: string, paths: string[]) => invoke<void>('fs:download', id, paths),
    upload: (id: string, remoteDir: string, localPaths?: string[]) =>
      invoke<void>('fs:upload', id, remoteDir, localPaths),
    onTransfer: (cb: (e: TransferEvent) => void) => subscribe('fs:transfer', cb),
    /** Resolves a dropped File to its path on disk (File.path was removed in Electron 32). */
    pathFor: (file: File): string => webUtils.getPathForFile(file)
  },
  dialog: {
    pickPrivateKey: () => invoke<string | null>('dialog:pickPrivateKey')
  },
  files: {
    saveText: (defaultFileName: string, content: string) =>
      invoke<boolean>('files:saveText', defaultFileName, content)
  },
  menu: {
    onCommand: (cb: (id: string) => void) => subscribe<string>('menu:command', cb)
  },
  clipboard: {
    // Electron 44 removed the clipboard module from preload scripts, so the
    // main process owns it (no permission prompt, unlike navigator.clipboard).
    writeText: (text: string) => invoke<void>('clipboard:writeText', text),
    readText: () => invoke<string>('clipboard:readText')
  }
}

contextBridge.exposeInMainWorld('api', api)

export type FactermApi = typeof api
