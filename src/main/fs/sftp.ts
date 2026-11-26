import type { Client, SFTPWrapper, FileEntryWithStats } from 'ssh2'
import type { FileEntry } from '../../shared/types'
import { joinPath } from '../../shared/paths'
import { modeString, sortEntries, type FileBackend } from './backend'

const S_IFMT = 0o170000
const S_IFDIR = 0o040000
const S_IFLNK = 0o120000

const p = <T>(fn: (cb: (err: Error | null | undefined, value: T) => void) => void): Promise<T> =>
  new Promise((resolve, reject) => fn((err, value) => (err ? reject(err) : resolve(value))))

/** Real SFTP, riding the same SSH connection as the terminal. */
export async function createSftpBackend(client: Client): Promise<FileBackend> {
  const sftp = await p<SFTPWrapper>((cb) => client.sftp(cb))
  const home = await p<string>((cb) => sftp.realpath('.', cb)).catch(() => '/')

  async function toEntry(dir: string, item: FileEntryWithStats): Promise<FileEntry> {
    const attrs = item.attrs
    const isLink = (attrs.mode & S_IFMT) === S_IFLNK
    let isDir = (attrs.mode & S_IFMT) === S_IFDIR
    let size = attrs.size
    let mtime = attrs.mtime * 1000
    if (isLink) {
      // Resolve the target so a link to a directory can be entered.
      const target = await p<import('ssh2').Stats>((cb) =>
        sftp.stat(joinPath(dir, item.filename, '/'), cb)
      ).catch(() => null)
      if (target) {
        isDir = target.isDirectory()
        size = target.size
        mtime = target.mtime * 1000
      }
    }
    // `longname` is an `ls -l` line: perms links owner group size ...
    const owner = item.longname.trim().split(/\s+/)[2] ?? String(attrs.uid)
    return {
      name: item.filename,
      type: isDir ? 'dir' : 'file',
      link: isLink,
      size,
      mtime,
      mode: modeString(attrs.mode & 0o777, isDir, isLink),
      owner
    }
  }

  const backend: FileBackend = {
    info: { available: true, label: 'SFTP', simulated: false, sep: '/', home },
    async list(path) {
      const items = await p<FileEntryWithStats[]>((cb) => sftp.readdir(path, cb))
      const entries = await Promise.all(
        items.filter((i) => i.filename !== '.' && i.filename !== '..').map((i) => toEntry(path, i))
      )
      return sortEntries(entries)
    },
    async stat(path) {
      const s = await p<import('ssh2').Stats>((cb) => sftp.stat(path, cb)).catch(() => null)
      if (!s) return null
      return {
        name: path,
        type: s.isDirectory() ? 'dir' : 'file',
        link: false,
        size: s.size,
        mtime: s.mtime * 1000,
        mode: modeString(s.mode & 0o777, s.isDirectory(), false),
        owner: String(s.uid)
      }
    },
    async mkdir(path) {
      await p<void>((cb) => sftp.mkdir(path, cb as (err: Error | null | undefined) => void))
    },
    async rename(from, to) {
      await p<void>((cb) => sftp.rename(from, to, cb as (err: Error | null | undefined) => void))
    },
    async remove(path) {
      const entry = await backend.stat(path)
      if (entry?.type === 'dir') {
        for (const child of await backend.list(path)) {
          await backend.remove(joinPath(path, child.name, '/'))
        }
        await p<void>((cb) => sftp.rmdir(path, cb as (err: Error | null | undefined) => void))
      } else {
        await p<void>((cb) => sftp.unlink(path, cb as (err: Error | null | undefined) => void))
      }
    },
    async download(remotePath, localPath, onProgress) {
      await p<void>((cb) =>
        sftp.fastGet(
          remotePath,
          localPath,
          { step: (done, _chunk, total) => onProgress(done, total) },
          cb as (err: Error | null | undefined) => void
        )
      )
    },
    async upload(localPath, remotePath, onProgress) {
      await p<void>((cb) =>
        sftp.fastPut(
          localPath,
          remotePath,
          { step: (done, _chunk, total) => onProgress(done, total) },
          cb as (err: Error | null | undefined) => void
        )
      )
    }
  }
  return backend
}
