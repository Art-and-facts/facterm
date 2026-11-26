/** Path helpers that work for both POSIX (SFTP, sim) and local Windows paths. */
export type Sep = '/' | '\\'

export function joinPath(dir: string, name: string, sep: Sep): string {
  return dir.endsWith(sep) ? dir + name : dir + sep + name
}

export function parentPath(path: string, sep: Sep): string {
  const trimmed = path.length > 1 && path.endsWith(sep) ? path.slice(0, -1) : path
  const i = trimmed.lastIndexOf(sep)
  if (i < 0) return trimmed
  if (i === 0) return sep
  // "C:\" must stay "C:\" rather than becoming "C:".
  if (sep === '\\' && /^[A-Za-z]:$/.test(trimmed.slice(0, i))) return trimmed.slice(0, i + 1)
  return trimmed.slice(0, i)
}

export function baseName(path: string, sep: Sep): string {
  const trimmed = path.length > 1 && path.endsWith(sep) ? path.slice(0, -1) : path
  return trimmed.slice(trimmed.lastIndexOf(sep) + 1) || trimmed
}

/** Split into clickable breadcrumb segments: [{label, path}]. */
export function breadcrumbs(path: string, sep: Sep): { label: string; path: string }[] {
  const parts = path.split(sep).filter(Boolean)
  const out: { label: string; path: string }[] = []
  let acc = ''
  if (sep === '/') out.push({ label: '/', path: '/' })
  parts.forEach((part, i) => {
    if (sep === '/') acc = `${acc}/${part}`
    else acc = i === 0 ? `${part}${sep}` : joinPath(acc, part, sep)
    out.push({ label: part, path: acc })
  })
  return out
}

export function folderParts(folder: string): string[] {
  return folder.split('/').filter(Boolean)
}

export function formatSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`
  const units = ['KB', 'MB', 'GB', 'TB']
  let v = bytes / 1024
  let i = 0
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024
    i++
  }
  return `${v >= 100 ? v.toFixed(0) : v.toFixed(1)} ${units[i]}`
}
