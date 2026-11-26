import type { FileEntry, FsInfo } from '../../shared/types'

export type Progress = (transferred: number, total: number) => void

/**
 * What the file explorer talks to. One implementation per kind of session:
 * real SFTP over SSH, the local filesystem, and an in-memory simulated one.
 * Paths are always absolute and use `info.sep`.
 */
export interface FileBackend {
  readonly info: FsInfo
  list(path: string): Promise<FileEntry[]>
  stat(path: string): Promise<FileEntry | null>
  mkdir(path: string): Promise<void>
  rename(from: string, to: string): Promise<void>
  /** Removes a file, or a directory with everything in it. */
  remove(path: string): Promise<void>
  /** Copies a file from this backend to a local path. */
  download(remotePath: string, localPath: string, onProgress: Progress): Promise<void>
  /** Copies a local file into this backend. */
  upload(localPath: string, remotePath: string, onProgress: Progress): Promise<void>
}

export function modeString(mode: number, isDir: boolean, isLink: boolean): string {
  const bits = 'rwxrwxrwx'
  let out = isLink ? 'l' : isDir ? 'd' : '-'
  for (let i = 0; i < 9; i++) out += mode & (1 << (8 - i)) ? bits[i] : '-'
  return out
}

export function sortEntries(entries: FileEntry[]): FileEntry[] {
  return entries.sort((a, b) =>
    a.type === b.type ? a.name.localeCompare(b.name) : a.type === 'dir' ? -1 : 1
  )
}
