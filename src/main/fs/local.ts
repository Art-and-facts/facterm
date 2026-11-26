import { createReadStream, createWriteStream } from 'fs'
import { lstat, mkdir, readdir, rename, rm, stat } from 'fs/promises'
import { homedir } from 'os'
import { join } from 'path'
import { pipeline } from 'stream/promises'
import type { FileEntry } from '../../shared/types'
import { modeString, sortEntries, type FileBackend, type Progress } from './backend'

async function toEntry(path: string, name: string): Promise<FileEntry | null> {
  try {
    const l = await lstat(path)
    const isLink = l.isSymbolicLink()
    // A symlink reports what it points at, so linked directories are navigable.
    const target = isLink ? await stat(path).catch(() => l) : l
    return {
      name,
      type: target.isDirectory() ? 'dir' : 'file',
      link: isLink,
      size: target.size,
      mtime: target.mtimeMs,
      mode: modeString(l.mode & 0o777, target.isDirectory(), isLink),
      owner: String(l.uid)
    }
  } catch {
    return null
  }
}

async function copyWithProgress(from: string, to: string, onProgress: Progress): Promise<void> {
  const total = (await stat(from)).size
  let done = 0
  const input = createReadStream(from)
  input.on('data', (chunk) => onProgress((done += chunk.length), total))
  await pipeline(input, createWriteStream(to))
  onProgress(total, total)
}

export const localBackend: FileBackend = {
  info: {
    available: true,
    label: 'LOCAL',
    simulated: false,
    sep: process.platform === 'win32' ? '\\' : '/',
    home: homedir()
  },
  async list(path) {
    const names = await readdir(path)
    const entries = await Promise.all(names.map((n) => toEntry(join(path, n), n)))
    return sortEntries(entries.filter((e): e is FileEntry => e !== null))
  },
  async stat(path) {
    return toEntry(path, path)
  },
  async mkdir(path) {
    await mkdir(path)
  },
  async rename(from, to) {
    await rename(from, to)
  },
  async remove(path) {
    await rm(path, { recursive: true })
  },
  download: copyWithProgress,
  upload: copyWithProgress
}
