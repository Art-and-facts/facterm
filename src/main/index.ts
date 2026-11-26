import './userData'
import { app, clipboard, shell, BrowserWindow, ipcMain, dialog, nativeImage } from 'electron'
import { join } from 'path'
import { electronApp, optimizer, is } from '@electron-toolkit/utils'
import * as sessions from './sessions'
import { openSsh } from './ssh'
import { openLocal } from './pty'
import { openSim } from './sim/session'
import * as store from './store'
import * as transfers from './transfers'
import { buildMenu } from './menu'
import { sendChat, analyzeDevice } from './ai'
import { saveText } from './files'
import { makeEmitter } from './sessions'
import type { AiSettings, ChatMessage, SessionProfile } from '../shared/types'

const isMac = process.platform === 'darwin'
let mainWindow: BrowserWindow | null = null

function getIconPath(): string {
  // nativeImage only decodes .ico on Windows and .icns on macOS — a PNG is
  // the one format it loads reliably on every platform, so runtime window
  // and dock icons use it regardless of what electron-builder packages.
  return is.dev
    ? join(__dirname, '../../resources/icon.png')
    : join(process.resourcesPath, 'icon.png')
}

function createWindow(): void {
  const icon = nativeImage.createFromPath(getIconPath())

  const win = new BrowserWindow({
    width: 1480,
    height: 920,
    minWidth: 900,
    minHeight: 560,
    show: false,
    title: 'facterm',
    autoHideMenuBar: true,
    backgroundColor: '#17191c',
    // macOS: drop the title bar so the toolbar can sit beside the traffic lights.
    ...(isMac
      ? { titleBarStyle: 'hiddenInset' as const, trafficLightPosition: { x: 14, y: 12 } }
      : {}),
    icon,
    webPreferences: {
      preload: join(__dirname, '../preload/index.mjs'),
      sandbox: false,
      contextIsolation: true,
      nodeIntegration: false
    }
  })
  mainWindow = win

  if (isMac && !icon.isEmpty()) app.dock?.setIcon(icon)

  win.on('ready-to-show', () => win.show())
  win.on('closed', () => {
    mainWindow = null
  })

  win.webContents.setWindowOpenHandler((details) => {
    shell.openExternal(details.url)
    return { action: 'deny' }
  })

  if (is.dev && process.env.ELECTRON_RENDERER_URL) {
    win.loadURL(process.env.ELECTRON_RENDERER_URL)
  } else {
    win.loadFile(join(__dirname, '../renderer/index.html'))
  }
}

async function backendFor(sessionId: string) {
  const backend = await sessions.get(sessionId)?.backend()
  if (!backend) throw new Error('This session has no file view.')
  return backend
}

function registerIpcHandlers(): void {
  // --- Saved sessions + folders (encrypted local storage) ---
  ipcMain.handle('store:getLibrary', () => store.getLibrary())
  ipcMain.handle('store:setLibrary', (_e, library: store.Library) => store.setLibrary(library))

  // --- AI (BYOAI) settings ---
  ipcMain.handle('store:getAiSettings', () => store.getAiSettings())
  ipcMain.handle('store:saveAiSettings', (_e, settings: AiSettings) =>
    store.saveAiSettings(settings)
  )

  // --- Terminal sessions: SSH, local shell and simulated devices share one wire format ---
  ipcMain.handle(
    'terminal:open',
    (e, sessionId: string, profile: SessionProfile, cols: number, rows: number) => {
      const sender = e.sender
      try {
        const session =
          profile.type === 'ssh'
            ? openSsh(sessionId, profile, sender, cols, rows)
            : profile.type === 'sim'
              ? openSim(sessionId, profile, sender, cols)
              : openLocal(sessionId, sender, cols, rows)
        sessions.register(sessionId, session)
      } catch (err) {
        makeEmitter(sender, sessionId).status('error', (err as Error).message)
      }
    }
  )
  ipcMain.on('terminal:write', (_e, id: string, data: string) => sessions.get(id)?.write(data))
  ipcMain.on('terminal:resize', (_e, id: string, cols: number, rows: number) =>
    sessions.get(id)?.resize(cols, rows)
  )
  ipcMain.handle('terminal:close', (_e, id: string) => sessions.close(id))

  // --- File explorer (SFTP / local / simulated) ---
  ipcMain.handle('fs:info', async (_e, id: string) => {
    const backend = await sessions.get(id)?.backend()
    return backend?.info ?? null
  })
  ipcMain.handle('fs:list', async (_e, id: string, path: string) =>
    (await backendFor(id)).list(path)
  )
  ipcMain.handle('fs:mkdir', async (_e, id: string, path: string) =>
    (await backendFor(id)).mkdir(path)
  )
  ipcMain.handle('fs:rename', async (_e, id: string, from: string, to: string) =>
    (await backendFor(id)).rename(from, to)
  )
  ipcMain.handle('fs:remove', async (_e, id: string, paths: string[]) => {
    const backend = await backendFor(id)
    for (const p of paths) await backend.remove(p)
  })
  ipcMain.handle('fs:download', async (_e, id: string, paths: string[]) => {
    if (mainWindow) await transfers.download(mainWindow, await backendFor(id), id, paths)
  })
  ipcMain.handle('fs:upload', async (_e, id: string, remoteDir: string, localPaths?: string[]) => {
    if (mainWindow)
      await transfers.upload(mainWindow, await backendFor(id), id, remoteDir, localPaths)
  })

  // --- Clipboard (terminal copy/paste) ---
  ipcMain.handle('clipboard:writeText', async (_e, text: string) =>
    clipboard.writeText(String(text))
  )
  ipcMain.handle('clipboard:readText', async () => clipboard.readText())

  // --- File picker for private keys ---
  ipcMain.handle('dialog:pickPrivateKey', async () => {
    const result = await dialog.showOpenDialog(mainWindow!, {
      properties: ['openFile', 'showHiddenFiles']
    })
    return result.canceled ? null : result.filePaths[0]
  })

  // --- AI chat ---
  ipcMain.handle(
    'ai:chat',
    async (_e, settings: AiSettings, messages: ChatMessage[], terminalContext: string) =>
      await sendChat(settings, messages, terminalContext)
  )
  ipcMain.handle(
    'ai:analyzeDevice',
    async (_e, settings: AiSettings, terminalContext: string) =>
      await analyzeDevice(settings, terminalContext)
  )

  // --- Export terminal content / analysis to disk ---
  ipcMain.handle('files:saveText', async (_e, defaultFileName: string, content: string) =>
    saveText(mainWindow!, defaultFileName, content)
  )
}

app.whenReady().then(() => {
  electronApp.setAppUserModelId('com.facterm.app')

  app.on('browser-window-created', (_, window) => {
    optimizer.watchWindowShortcuts(window)
  })

  registerIpcHandlers()
  buildMenu(() => mainWindow, is.dev)
  createWindow()

  app.on('activate', () => {
    if (BrowserWindow.getAllWindows().length === 0) createWindow()
  })
})

app.on('window-all-closed', () => {
  sessions.closeAll()
  if (!isMac) app.quit()
})
