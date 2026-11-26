import type { FileEntry } from '../../shared/types'
import { modeString, sortEntries } from '../fs/backend'

/**
 * In-memory POSIX-style filesystem for SIMULATED sessions. It backs both the
 * simulated shell (ls, cat, cd, ...) and the file explorer, so the two always
 * agree. Nothing here touches the real disk.
 */
export interface VNode {
  type: 'dir' | 'file' | 'link'
  mode: number
  owner: string
  mtime: number
  data?: Buffer
  children?: Map<string, VNode>
  target?: string
}

export function normalize(cwd: string, path: string): string {
  const parts = (path.startsWith('/') ? path : `${cwd}/${path}`).split('/')
  const out: string[] = []
  for (const part of parts) {
    if (!part || part === '.') continue
    if (part === '..') out.pop()
    else out.push(part)
  }
  return '/' + out.join('/')
}

export function split(path: string): { dir: string; name: string } {
  const i = path.lastIndexOf('/')
  return { dir: i <= 0 ? '/' : path.slice(0, i), name: path.slice(i + 1) }
}

export class VFS {
  readonly root: VNode = {
    type: 'dir',
    mode: 0o755,
    owner: 'root',
    mtime: Date.now(),
    children: new Map()
  }

  /** Looks a node up, optionally following a final symlink. */
  get(path: string, follow = true): VNode | null {
    let node: VNode = this.root
    const parts = path.split('/').filter(Boolean)
    for (let i = 0; i < parts.length; i++) {
      if (node.type === 'link' && node.target) node = this.get(node.target) ?? node
      const next = node.children?.get(parts[i])
      if (!next) return null
      node = next
    }
    if (follow && node.type === 'link' && node.target) return this.get(node.target)
    return node
  }

  mkdir(path: string, owner = 'root', mode = 0o755): VNode {
    const { dir, name } = split(path)
    const parent = this.get(dir)
    if (!parent || parent.type !== 'dir')
      throw new Error(`cannot create directory '${path}': No such file or directory`)
    if (parent.children!.has(name))
      throw new Error(`cannot create directory '${path}': File exists`)
    const node: VNode = { type: 'dir', mode, owner, mtime: Date.now(), children: new Map() }
    parent.children!.set(name, node)
    parent.mtime = Date.now()
    return node
  }

  /** Creates parents as needed, like `mkdir -p`. */
  mkdirp(path: string, owner = 'root'): void {
    let acc = ''
    for (const part of path.split('/').filter(Boolean)) {
      acc += '/' + part
      if (!this.get(acc)) this.mkdir(acc, owner)
    }
  }

  write(path: string, data: Buffer | string, owner = 'root', mode = 0o644, append = false): void {
    const { dir, name } = split(path)
    const parent = this.get(dir)
    if (!parent || parent.type !== 'dir') throw new Error(`${path}: No such file or directory`)
    const buf = typeof data === 'string' ? Buffer.from(data) : data
    const existing = parent.children!.get(name)
    if (existing?.type === 'dir') throw new Error(`${path}: Is a directory`)
    parent.children!.set(name, {
      type: 'file',
      mode: existing?.mode ?? mode,
      owner: existing?.owner ?? owner,
      mtime: Date.now(),
      data: append && existing?.data ? Buffer.concat([existing.data, buf]) : buf
    })
    parent.mtime = Date.now()
  }

  symlink(path: string, target: string, owner = 'root'): void {
    const { dir, name } = split(path)
    this.get(dir)!.children!.set(name, {
      type: 'link',
      mode: 0o777,
      owner,
      mtime: Date.now(),
      target
    })
  }

  remove(path: string, recursive = false): void {
    const { dir, name } = split(path)
    const parent = this.get(dir)
    const node = parent?.children?.get(name)
    if (!parent || !node) throw new Error(`cannot remove '${path}': No such file or directory`)
    if (node.type === 'dir' && node.children!.size && !recursive)
      throw new Error(`cannot remove '${path}': Directory not empty`)
    parent.children!.delete(name)
    parent.mtime = Date.now()
  }

  rename(from: string, to: string): void {
    const a = split(from)
    const b = split(to)
    const src = this.get(a.dir)?.children?.get(a.name)
    const dest = this.get(b.dir)
    if (!src) throw new Error(`cannot stat '${from}': No such file or directory`)
    if (!dest || dest.type !== 'dir') throw new Error(`cannot move to '${to}': No such directory`)
    if (dest.children!.has(b.name)) throw new Error(`cannot move to '${to}': File exists`)
    this.get(a.dir)!.children!.delete(a.name)
    dest.children!.set(b.name, src)
  }

  size(node: VNode): number {
    if (node.type === 'dir') return 4096
    if (node.type === 'link') return node.target?.length ?? 0
    return node.data?.length ?? 0
  }

  entry(name: string, node: VNode): FileEntry {
    const resolved = node.type === 'link' && node.target ? (this.get(node.target) ?? node) : node
    const isDir = resolved.type === 'dir'
    return {
      name,
      type: isDir ? 'dir' : 'file',
      link: node.type === 'link',
      size: this.size(resolved),
      mtime: node.mtime,
      mode: modeString(node.mode, isDir, node.type === 'link'),
      owner: node.owner
    }
  }

  list(path: string): FileEntry[] {
    const node = this.get(path)
    if (!node || node.type !== 'dir') throw new Error(`${path}: No such directory`)
    return sortEntries([...node.children!].map(([name, child]) => this.entry(name, child)))
  }
}

const day = 86_400_000

/** A believable Linux box. Content is deterministic per hostname. */
export function seedLinuxFs(host: string, user: string, ip: string): VFS {
  const fs = new VFS()
  for (const d of [
    'bin',
    'boot',
    'dev',
    'etc',
    'home',
    'opt',
    'proc',
    'root',
    'srv',
    'sys',
    'tmp',
    'usr',
    'var'
  ])
    fs.mkdir('/' + d)
  fs.mkdirp('/etc/nginx/conf.d')
  fs.mkdirp('/etc/ssh')
  fs.mkdirp('/var/log/nginx')
  fs.mkdirp('/var/www/html')
  fs.mkdirp('/opt/app/releases')
  fs.mkdirp(`/home/${user}/backups`, user)
  fs.mkdirp(`/home/${user}/.ssh`, user)
  fs.mkdirp('/usr/local/bin')

  const isDb = host.startsWith('db')
  fs.write('/etc/hostname', host + '\n')
  fs.write(
    '/etc/hosts',
    `127.0.0.1\tlocalhost\n${ip}\t${host}\n10.20.0.11\tweb-01\n10.20.0.21\tdb-01\n10.20.0.2\tcore-sw-01\n10.20.0.1\tedge-rtr-01\n`
  )
  fs.write(
    '/etc/os-release',
    'PRETTY_NAME="Ubuntu 24.04.1 LTS"\nNAME="Ubuntu"\nVERSION_ID="24.04"\nID=ubuntu\n'
  )
  fs.write(
    '/etc/passwd',
    `root:x:0:0:root:/root:/bin/bash\n${user}:x:1000:1000:${user}:/home/${user}:/bin/bash\nwww-data:x:33:33:www-data:/var/www:/usr/sbin/nologin\n`
  )
  fs.write(
    '/etc/ssh/sshd_config',
    '# SIMULATED FILE\nPort 22\nPermitRootLogin no\nPasswordAuthentication no\nPubkeyAuthentication yes\nUsePAM yes\nX11Forwarding no\nClientAliveInterval 60\n'
  )
  fs.write(
    '/etc/nginx/nginx.conf',
    'user www-data;\nworker_processes auto;\nevents { worker_connections 1024; }\nhttp {\n  include /etc/nginx/mime.types;\n  access_log /var/log/nginx/access.log;\n  error_log  /var/log/nginx/error.log warn;\n  server {\n    listen 80;\n    server_name _;\n    root /var/www/html;\n    location / { try_files $uri $uri/ =404; }\n  }\n}\n'
  )
  fs.write(
    '/var/www/html/index.html',
    `<!doctype html>\n<title>${host}</title>\n<h1>${host}</h1>\n`
  )

  const msgs = [
    `sshd[812]: Accepted publickey for ${user} from 10.20.0.50 port 51522 ssh2`,
    'systemd[1]: Started Session 14 of User ' + user + '.',
    'CRON[2210]: (root) CMD (/usr/local/bin/rotate-logs)',
    'kernel: [UFW BLOCK] IN=eth0 OUT= SRC=203.0.113.9 DST=' + ip + ' PROTO=TCP DPT=23',
    'sshd[1203]: Failed password for invalid user admin from 198.51.100.23 port 40122 ssh2',
    isDb
      ? 'postgres[941]: checkpoint complete: wrote 312 buffers (1.9%)'
      : 'nginx[701]: worker process 702 exited with code 0',
    'systemd-resolved[455]: Using DNS server 10.20.0.1.',
    'kernel: TCP: request_sock_TCP: Possible SYN flooding on port 443. Sending cookies.'
  ]
  let log = ''
  for (let i = 0; i < 60; i++) {
    const t = new Date(Date.now() - (60 - i) * 97_000)
    const stamp = t.toLocaleString('en-US', {
      month: 'short',
      day: '2-digit',
      hour: '2-digit',
      minute: '2-digit',
      second: '2-digit',
      hour12: false
    })
    log += `${stamp} ${host} ${msgs[i % msgs.length]}\n`
  }
  fs.write('/var/log/syslog', log)
  fs.write(
    '/var/log/auth.log',
    log
      .split('\n')
      .filter((l) => l.includes('sshd'))
      .join('\n') + '\n'
  )
  let access = ''
  for (let i = 0; i < 40; i++)
    access += `10.20.0.${50 + (i % 9)} - - [13/Oct/2026:09:${String(10 + (i % 40)).padStart(2, '0')}:00 +0000] "GET /${['', 'api/health', 'static/app.js', 'login'][i % 4]} HTTP/1.1" ${[200, 200, 304, 404, 500][i % 5]} ${300 + i * 17}\n`
  fs.write('/var/log/nginx/access.log', access)
  fs.write(
    '/var/log/nginx/error.log',
    '2026/10/13 09:14:02 [error] 702#702: *18 open() "/var/www/html/favicon.ico" failed (2: No such file or directory)\n'
  )

  fs.write(
    `/home/${user}/notes.txt`,
    `${host} runbook\n- rotate keys quarterly\n- patch window: Tuesdays 02:00 UTC\n- on-call: netops@example.invalid\n`,
    user
  )
  fs.write(
    `/home/${user}/deploy.sh`,
    '#!/bin/bash\nset -euo pipefail\necho "deploying (simulated)"\n',
    user,
    0o755
  )
  fs.write(`/home/${user}/.bashrc`, '# ~/.bashrc (simulated)\nalias ll="ls -alF"\n', user)
  fs.write(
    `/home/${user}/.ssh/authorized_keys`,
    'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIEXAMPLEONLY ops@example.invalid\n',
    user,
    0o600
  )
  fs.write(`/home/${user}/backups/${host}-2026-10-12.tar.gz`, Buffer.alloc(48_213, 7), user)
  fs.write(`/home/${user}/backups/${host}-2026-10-06.tar.gz`, Buffer.alloc(47_090, 7), user)
  fs.write('/opt/app/releases/v1.4.2.txt', 'release notes (simulated)\n')
  fs.symlink('/opt/app/current', '/opt/app/releases', user)
  fs.write(
    '/usr/local/bin/rotate-logs',
    '#!/bin/sh\nlogrotate /etc/logrotate.conf\n',
    'root',
    0o755
  )

  // Make mtimes look lived-in rather than "created a millisecond ago".
  const age = (n: VNode, i: number): void => {
    n.mtime = Date.now() - (i % 40) * day - ((i * 3_700_000) % day)
    n.children?.forEach((c, _k) => age(c, i + 1 + c.mode))
  }
  age(fs.root, 3)
  return fs
}
