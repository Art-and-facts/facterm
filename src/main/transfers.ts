import { BrowserWindow, dialog, type WebContents } from 'electron'
import { randomUUID } from 'crypto'
import { mkdir, readdir, stat } from 'fs/promises'
import { join } from 'path'
import type { FileBackend } from './fs/backend'
import { baseName, joinPath } from '../shared/paths'
import { safeSend } from './safeSend'
import type { TransferEvent } from '../shared/types'

type Job = { kind: 'dir'; to: string } | { kind: 'file'; from: string; to: string; size: number }

async function planDownload(b: FileBackend, remote: string, local: string): Promise<Job[]> {
  const entry = await b.stat(remote)
  if (!entry) throw new Error(`${remote}: no such file`)
  if (entry.type === 'file') return [{ kind: 'file', from: remote, to: local, size: entry.size }]
  const jobs: Job[] = [{ kind: 'dir', to: local }]
  for (const child of await b.list(remote)) {
    jobs.push(
      ...(await planDownload(b, joinPath(remote, child.name, b.info.sep), join(local, child.name)))
    )
  }
  return jobs
}

async function planUpload(b: FileBackend, local: string, remote: string): Promise<Job[]> {
  const s = await stat(local)
  if (!s.isDirectory()) return [{ kind: 'file', from: local, to: remote, size: s.size }]
  const jobs: Job[] = [{ kind: 'dir', to: remote }]
  for (const name of await readdir(local)) {
    jobs.push(...(await planUpload(b, join(local, name), joinPath(remote, name, b.info.sep))))
  }
  return jobs
}

async function run(
  b: FileBackend,
  sender: WebContents,
  sessionId: string,
  name: string,
  direction: 'up' | 'down',
  jobs: Job[]
): Promise<void> {
  const id = randomUUID()
  const total = jobs.reduce((n, j) => n + (j.kind === 'file' ? j.size : 0), 0)
  let base = 0
  let last = 0
  const emit = (state: TransferEvent['state'], transferred: number, error?: string): void =>
    safeSend(sender, 'fs:transfer', {
      id,
      sessionId,
      name,
      direction,
      transferred,
      total,
      state,
      error
    })

  emit('active', 0)
  try {
    for (const job of jobs) {
      if (job.kind === 'dir') {
        if (direction === 'down') await mkdir(job.to, { recursive: true })
        else
          await b.mkdir(job.to).catch(async (err) => {
            // Merging into an existing remote folder is fine.
            if (!(await b.stat(job.to))) throw err
          })
        continue
      }
      const progress = (done: number): void => {
        const now = Date.now()
        if (now - last < 100) return // keep the IPC channel quiet
        last = now
        emit('active', base + done)
      }
      if (direction === 'down') await b.download(job.from, job.to, progress)
      else await b.upload(job.from, job.to, progress)
      base += job.size
    }
    emit('done', total)
  } catch (err) {
    emit('error', base, (err as Error).message)
  }
}

/** Asks once before overwriting anything that already exists. */
async function confirmOverwrite(win: BrowserWindow, names: string[]): Promise<boolean> {
  if (!names.length) return true
  const { response } = await dialog.showMessageBox(win, {
    type: 'warning',
    buttons: ['Replace', 'Cancel'],
    defaultId: 1,
    cancelId: 1,
    message: `${names.length === 1 ? `"${names[0]}" already exists` : `${names.length} items already exist`} at the destination.`,
    detail:
      names.length > 1 ? names.slice(0, 8).join('\n') : 'Replacing it overwrites its contents.'
  })
  return response === 0
}

export async function download(
  win: BrowserWindow,
  b: FileBackend,
  sessionId: string,
  remotePaths: string[]
): Promise<void> {
  const sender = win.webContents
  const sep = b.info.sep
  const entries = await Promise.all(remotePaths.map((p) => b.stat(p)))

  if (remotePaths.length === 1 && entries[0]?.type === 'file') {
    const res = await dialog.showSaveDialog(win, { defaultPath: baseName(remotePaths[0], sep) })
    if (res.canceled || !res.filePath) return
    const name = baseName(remotePaths[0], sep)
    void run(
      b,
      sender,
      sessionId,
      name,
      'down',
      await planDownload(b, remotePaths[0], res.filePath)
    )
    return
  }

  const res = await dialog.showOpenDialog(win, {
    title: 'Download to folder',
    properties: ['openDirectory', 'createDirectory']
  })
  if (res.canceled || !res.filePaths[0]) return
  const dest = res.filePaths[0]
  const existing: string[] = []
  for (const p of remotePaths) {
    if (
      await stat(join(dest, baseName(p, sep))).then(
        () => true,
        () => false
      )
    )
      existing.push(baseName(p, sep))
  }
  if (!(await confirmOverwrite(win, existing))) return
  for (const p of remotePaths) {
    const name = baseName(p, sep)
    void run(b, sender, sessionId, name, 'down', await planDownload(b, p, join(dest, name)))
  }
}

export async function upload(
  win: BrowserWindow,
  b: FileBackend,
  sessionId: string,
  remoteDir: string,
  localPaths?: string[]
): Promise<void> {
  let paths = localPaths
  if (!paths) {
    const res = await dialog.showOpenDialog(win, {
      title: 'Upload to ' + remoteDir,
      properties: ['openFile', 'openDirectory', 'multiSelections']
    })
    if (res.canceled) return
    paths = res.filePaths
  }
  const sep = b.info.sep
  const existing: string[] = []
  for (const p of paths) {
    const name = baseName(p, process.platform === 'win32' ? '\\' : '/')
    if (await b.stat(joinPath(remoteDir, name, sep))) existing.push(name)
  }
  if (!(await confirmOverwrite(win, existing))) return
  for (const p of paths) {
    const name = baseName(p, process.platform === 'win32' ? '\\' : '/')
    void run(
      b,
      win.webContents,
      sessionId,
      name,
      'up',
      await planUpload(b, p, joinPath(remoteDir, name, sep))
    )
  }
}
