import { readFile, writeFile } from 'fs/promises'
import type { FileBackend } from '../fs/backend'
import type { VFS } from './vfs'
import { split } from './vfs'

/** File explorer backend for a SIMULATED session: reads/writes the in-memory VFS. */
export function createSimBackend(vfs: VFS, user: string): FileBackend {
  return {
    info: { available: true, label: 'SIM', simulated: true, sep: '/', home: `/home/${user}` },
    async list(path) {
      return vfs.list(path)
    },
    async stat(path) {
      const { name } = split(path)
      const node = vfs.get(path, false)
      return node ? vfs.entry(name, node) : null
    },
    async mkdir(path) {
      vfs.mkdir(path, user)
    },
    async rename(from, to) {
      vfs.rename(from, to)
    },
    async remove(path) {
      vfs.remove(path, true)
    },
    async download(remotePath, localPath, onProgress) {
      const node = vfs.get(remotePath)
      if (!node?.data) throw new Error(`${remotePath}: not a file`)
      await writeFile(localPath, node.data)
      onProgress(node.data.length, node.data.length)
    },
    async upload(localPath, remotePath, onProgress) {
      const data = await readFile(localPath)
      if (data.length > 64 * 1024 * 1024)
        throw new Error('simulated filesystems are limited to 64 MB per file')
      vfs.write(remotePath, data, user)
      onProgress(data.length, data.length)
    }
  }
}
