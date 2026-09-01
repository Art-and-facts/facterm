import { app, shell, BrowserWindow, ipcMain, dialog, nativeImage } from 'electron'
import { join } from 'path'
import { electronApp, optimizer, is } from '@electron-toolkit/utils'
import * as ssh from './ssh'
import * as localPty from './pty'
import * as store from './store'
import { sendChat, analyzeDevice } from './ai'
import { saveText } from './files'
import type { AiSettings, ChatMessage, SshProfile } from '../shared/types'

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

  const mainWindow = new BrowserWindow({
    width: 1400,
    height: 900,
    minWidth: 900,
    minHeight: 600,
    show: false,
    autoHideMenuBar: true,
    backgroundColor: '#13161c',
    icon,
    webPreferences: {
      preload: join(__dirname, '../preload/index.mjs'),
      sandbox: false,
      contextIsolation: true,
      nodeIntegration: false
    }
  })

  if (process.platform === 'darwin' && !icon.isEmpty()) {
    app.dock?.setIcon(icon)
  }

  mainWindow.on('ready-to-show', () => mainWindow.show())

  mainWindow.webContents.setWindowOpenHandler((details) => {
    shell.openExternal(details.url)
    return { action: 'deny' }
  })

  if (is.dev && process.env.ELECTRON_RENDERER_URL) {
    mainWindow.loadURL(process.env.ELECTRON_RENDERER_URL)
  } else {
    mainWindow.loadFile(join(__dirname, '../renderer/index.html'))
  }

  registerIpcHandlers(mainWindow)
}

function registerIpcHandlers(mainWindow: BrowserWindow): void {
  // --- SSH profiles (encrypted local storage) ---
  ipcMain.handle('store:getProfiles', () => store.getProfiles())
  ipcMain.handle('store:saveProfile', (_e, profile: SshProfile) => store.saveProfile(profile))
  ipcMain.handle('store:deleteProfile', (_e, id: string) => store.deleteProfile(id))

  // --- AI (BYOAI) settings ---
  ipcMain.handle('store:getAiSettings', () => store.getAiSettings())
  ipcMain.handle('store:saveAiSettings', (_e, settings: AiSettings) =>
    store.saveAiSettings(settings)
  )

  // --- Terminal session lifecycle (local shell + SSH share the same wire format) ---
  ipcMain.handle('terminal:openLocal', (_e, cols: number, rows: number) =>
    localPty.open(mainWindow.webContents, cols, rows)
  )
  ipcMain.handle(
    'terminal:openSsh',
    async (_e, profile: SshProfile, cols: number, rows: number) =>
      await ssh.connect(profile, mainWindow.webContents, cols, rows)
  )
  ipcMain.on('terminal:write', (_e, sessionId: string, data: string) => {
    ssh.write(sessionId, data)
    localPty.write(sessionId, data)
  })
  ipcMain.on('terminal:resize', (_e, sessionId: string, cols: number, rows: number) => {
    ssh.resize(sessionId, cols, rows)
    localPty.resize(sessionId, cols, rows)
  })
  ipcMain.handle('terminal:close', (_e, sessionId: string) => {
    ssh.disconnect(sessionId)
    localPty.close(sessionId)
  })

  // --- File picker for private keys ---
  ipcMain.handle('dialog:pickPrivateKey', async () => {
    const result = await dialog.showOpenDialog(mainWindow, { properties: ['openFile'] })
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
    saveText(mainWindow, defaultFileName, content)
  )
}

app.whenReady().then(() => {
  electronApp.setAppUserModelId('com.netpet.app')

  app.on('browser-window-created', (_, window) => {
    optimizer.watchWindowShortcuts(window)
  })

  createWindow()

  app.on('activate', () => {
    if (BrowserWindow.getAllWindows().length === 0) createWindow()
  })
})

app.on('window-all-closed', () => {
  ssh.disconnectAll()
  localPty.closeAll()
  if (process.platform !== 'darwin') app.quit()
})
