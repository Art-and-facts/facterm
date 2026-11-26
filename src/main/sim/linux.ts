import type { SessionProfile } from '../../shared/types'
import { VFS, normalize, seedLinuxFs, split, type VNode } from './vfs'
import { visible, type IO, type Interpreter } from './session'

const c = (code: string, s: string): string => `\x1b[${code}m${s}\x1b[0m`
const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec']

function hash(s: string): number {
  let h = 2166136261
  for (const ch of s) h = Math.imul(h ^ ch.charCodeAt(0), 16777619)
  return h >>> 0
}

type Token = { op: '|' | '>' | '>>' | '&&' | ';' } | { word: string }

/** Quote-aware tokenizer with $VAR expansion. */
function tokenize(line: string, env: Record<string, string>): Token[] {
  const tokens: Token[] = []
  let cur = ''
  let has = false
  let quote: '"' | "'" | null = null
  const flush = (): void => {
    if (has) tokens.push({ word: cur })
    cur = ''
    has = false
  }
  for (let i = 0; i < line.length; i++) {
    const ch = line[i]
    if (quote) {
      if (ch === quote) quote = null
      else if (ch === '$' && quote === '"') {
        const m = /^\$([A-Za-z_][A-Za-z0-9_]*)/.exec(line.slice(i))
        if (m) ((cur += env[m[1]] ?? ''), (i += m[0].length - 1))
        else cur += ch
      } else cur += ch
    } else if (ch === '"' || ch === "'") {
      quote = ch
      has = true
    } else if (ch === '\\' && i + 1 < line.length) {
      cur += line[++i]
      has = true
    } else if (ch === ' ' || ch === '\t') flush()
    else if (ch === '|') (flush(), tokens.push({ op: '|' }))
    else if (ch === '&' && line[i + 1] === '&') (flush(), i++, tokens.push({ op: '&&' }))
    else if (ch === ';') (flush(), tokens.push({ op: ';' }))
    else if (ch === '>') {
      flush()
      if (line[i + 1] === '>') (i++, tokens.push({ op: '>>' }))
      else tokens.push({ op: '>' })
    } else if (ch === '$') {
      const m = /^\$([A-Za-z_][A-Za-z0-9_]*|\?)/.exec(line.slice(i))
      if (m) ((cur += env[m[1]] ?? ''), (i += m[0].length - 1), (has = true))
      else ((cur += ch), (has = true))
    } else ((cur += ch), (has = true))
  }
  flush()
  return tokens
}

function human(n: number): string {
  if (n < 1024) return String(n)
  const u = ['K', 'M', 'G']
  let v = n / 1024
  let i = 0
  while (v >= 1024 && i < 2) ((v /= 1024), i++)
  return (v < 10 ? v.toFixed(1) : Math.round(v)) + u[i]
}

export class LinuxShell implements Interpreter {
  vfs: VFS
  private cwd: string
  private user: string
  private host: string
  private ip: string
  private cols = 80
  private env: Record<string, string>
  private history: string[] = []
  private stop: (() => void) | null = null
  private readonly role: 'web' | 'db' | 'generic'
  private readonly bootTime: number

  constructor(profile: SessionProfile) {
    this.user = profile.username || 'admin'
    this.host = profile.name || profile.host || 'sim-host'
    this.ip = /^\d+\.\d+\.\d+\.\d+$/.test(profile.host) ? profile.host : '10.20.0.99'
    this.vfs = seedLinuxFs(this.host, this.user, this.ip)
    this.cwd = `/home/${this.user}`
    this.role = this.host.startsWith('web') ? 'web' : this.host.startsWith('db') ? 'db' : 'generic'
    this.bootTime =
      Date.now() - (9 + (hash(this.host) % 30)) * 86_400_000 - (hash(this.host) % 80_000) * 1000
    this.env = {
      HOME: `/home/${this.user}`,
      USER: this.user,
      HOSTNAME: this.host,
      SHELL: '/bin/bash',
      PWD: this.cwd,
      PATH: '/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin',
      LANG: 'en_US.UTF-8',
      TERM: 'xterm-256color'
    }
  }

  setSize(cols: number): void {
    if (cols > 0) this.cols = cols
  }

  banner(): string {
    return (
      c('1;33', `SIMULATED SESSION: ${this.host}`) +
      c('2', ' (no real network connection is made)') +
      '\n' +
      c('2', 'Welcome to Ubuntu 24.04.1 LTS (GNU/Linux 6.8.0-45-generic x86_64)') +
      '\n' +
      c('2', "Type 'help' for the commands this simulator understands.") +
      `\n\nLast login: ${new Date(Date.now() - 3_600_000 * 5).toUTCString().slice(0, 25)} from 10.20.0.50\n`
    )
  }

  private displayCwd(): string {
    const home = this.env.HOME
    return this.cwd === home
      ? '~'
      : this.cwd.startsWith(home + '/')
        ? '~' + this.cwd.slice(home.length)
        : this.cwd
  }

  prompt(): string {
    return `${c('1;32', `${this.user}@${this.host}`)}:${c('1;34', this.displayCwd())}${this.user === 'root' ? '#' : '$'} `
  }

  interrupt(): void {
    this.epoch++
    const stop = this.stop
    this.stop = null
    stop?.()
  }

  private abs(p: string): string {
    return normalize(this.cwd, p.startsWith('~') ? this.env.HOME + p.slice(1) : p)
  }

  /** Expands * and ? against the filesystem; leaves other words alone. */
  private glob(word: string): string[] {
    if (!/[*?]/.test(word)) return [word]
    const { dir, name } = split(word.includes('/') ? word : './' + word)
    const node = this.vfs.get(this.abs(dir))
    if (!node?.children) return [word]
    const re = new RegExp(
      '^' +
        name
          .replace(/[.+^${}()|[\]\\]/g, '\\$&')
          .replace(/\*/g, '.*')
          .replace(/\?/g, '.') +
        '$'
    )
    const hits = [...node.children.keys()]
      .filter((n) => re.test(n) && (!n.startsWith('.') || name.startsWith('.')))
      .sort()
    const prefix = word.includes('/') ? dir.replace(/\/$/, '') + '/' : ''
    return hits.length ? hits.map((h) => prefix + h) : [word]
  }

  complete(line: string): { start: number; options: string[] } {
    const start = line.lastIndexOf(' ') + 1
    const word = line.slice(start)
    if (start === 0) {
      return { start, options: COMMAND_NAMES.filter((n) => n.startsWith(word)) }
    }
    const slash = word.lastIndexOf('/')
    const dirPart = slash >= 0 ? word.slice(0, slash + 1) : ''
    const base = word.slice(slash + 1)
    const node = this.vfs.get(this.abs(dirPart || '.'))
    if (!node?.children) return { start, options: [] }
    const options = [...node.children.entries()]
      .filter(([n]) => n.startsWith(base) && (base.startsWith('.') || !n.startsWith('.')))
      .map(
        ([n, v]) =>
          dirPart +
          n +
          (this.vfs.get(this.abs(dirPart + n))?.type === 'dir' || v.type === 'dir' ? '/' : '')
      )
      .sort()
    return { start, options }
  }

  run(line: string, io: IO): void {
    this.history.push(line)
    const all = tokenize(line, this.env)
    // Split on `;` and `&&` and run the segments one after another.
    const segments: { tokens: Token[]; andThen: boolean }[] = [{ tokens: [], andThen: false }]
    for (const t of all) {
      if ('op' in t && (t.op === ';' || t.op === '&&'))
        segments.push({ tokens: [], andThen: t.op === '&&' })
      else segments[segments.length - 1].tokens.push(t)
    }
    const epoch = ++this.epoch
    const step = (i: number, lastOk: boolean): void => {
      if (epoch !== this.epoch) return // interrupted
      if (i >= segments.length) return io.end()
      const seg = segments[i]
      if (seg.andThen && !lastOk) return step(i + 1, false)
      if (!seg.tokens.length) {
        if (all.length && i === 0) {
          io.write(
            'bash: syntax error near unexpected token `' + ('op' in all[0] ? all[0].op : '') + "'\n"
          )
          return io.end()
        }
        return step(i + 1, lastOk)
      }
      this.runPipeline(seg.tokens, io, (ok) => step(i + 1, ok))
    }
    step(0, true)
  }

  private epoch = 0

  private runPipeline(tokens: Token[], io: IO, done: (ok: boolean) => void): void {
    // Split into pipeline stages and an optional trailing redirect.
    const stages: string[][] = [[]]
    let redirect: { path: string; append: boolean } | null = null
    for (let i = 0; i < tokens.length; i++) {
      const t = tokens[i]
      if ('word' in t) stages[stages.length - 1].push(t.word)
      else if (t.op === '|') stages.push([])
      else {
        const target = tokens[i + 1]
        if (!target || !('word' in target)) {
          io.write("bash: syntax error near unexpected token `newline'\n")
          return done(false)
        }
        redirect = { path: target.word, append: t.op === '>>' }
        i++
      }
    }
    if (stages.some((s) => !s.length)) {
      io.write("bash: syntax error near unexpected token `|'\n")
      return done(false)
    }

    const first = stages[0]
    // `sudo cmd` just runs cmd.
    for (const st of stages) if (st[0] === 'sudo' && st.length > 1) st.shift()

    if (
      stages.length === 1 &&
      !redirect &&
      STREAMING.has(first[0]) &&
      (first[0] !== 'tail' || first.includes('-f'))
    ) {
      this.stream(first, io, () => done(true))
      return
    }

    let output = ''
    let failed = false
    try {
      stages.forEach((argv, i) => {
        const args = argv.slice(1).flatMap((a) => (a.startsWith('-') ? [a] : this.glob(a)))
        output = this.exec(argv[0], args, i === 0 ? null : output, io)
      })
    } catch (err) {
      failed = true
      output = (err as Error).message
    }
    this.env['?'] = failed ? '1' : '0'

    if (redirect && !failed) {
      try {
        this.vfs.write(this.abs(redirect.path), output, this.user, 0o644, redirect.append)
        output = ''
      } catch (err) {
        output = `bash: ${(err as Error).message}`
      }
    }
    if (output) io.write(output.endsWith('\n') ? output : output + '\n')
    // Commands such as `exit` and `clear` end the session / screen themselves.
    if (!this.exited) done(!failed)
  }

  private exited = false

  // ---- commands -----------------------------------------------------------

  private exec(cmd: string, args: string[], input: string | null, io: IO): string {
    const flags = new Set(
      args.filter((a) => /^-[A-Za-z]+$/.test(a)).flatMap((a) => [...a.slice(1)])
    )
    const rest = args.filter((a) => !/^-[A-Za-z]+$/.test(a))
    const fail = (msg: string): never => {
      throw new Error(`${cmd}: ${msg}`)
    }
    const readFile = (p: string): string => {
      const node = this.vfs.get(this.abs(p))
      if (!node) return fail(`${p}: No such file or directory`)
      if (node.type === 'dir') return fail(`${p}: Is a directory`)
      if (node.data?.includes(0)) return fail(`${p}: binary file (not shown)`)
      return node.data?.toString('utf8') ?? ''
    }
    const textOf = (): string =>
      input !== null ? input : rest.length ? readFile(rest[rest.length - 1]) : ''

    switch (cmd) {
      case 'help':
        return (
          c('1', 'Simulated Linux shell') +
          ' — commands: ' +
          COMMAND_NAMES.join(' ') +
          '\nPipes (|) into grep/head/tail/wc/sort, and > / >> redirects work. Tab completes. Ctrl+C stops ping/tail -f.'
        )
      case 'pwd':
        return this.cwd
      case 'cd': {
        const target = rest[0] === '-' ? (this.env.OLDPWD ?? this.cwd) : this.abs(rest[0] ?? '~')
        const node = this.vfs.get(target)
        if (!node) return fail(`${rest[0]}: No such file or directory`)
        if (node.type !== 'dir') return fail(`${rest[0]}: Not a directory`)
        this.env.OLDPWD = this.cwd
        this.cwd = target
        this.env.PWD = target
        return ''
      }
      case 'ls':
      case 'll':
        return this.ls(cmd === 'll' ? ['-alF', ...args] : args)
      case 'cat':
        if (input !== null && !rest.length) return input
        return rest.map(readFile).join('')
      case 'echo':
        return args.filter((a) => a !== '-n').join(' ')
      case 'touch':
        for (const p of rest) {
          const abs = this.abs(p)
          const node = this.vfs.get(abs)
          if (node) node.mtime = Date.now()
          else this.vfs.write(abs, '', this.user)
        }
        return ''
      case 'mkdir':
        for (const p of rest) {
          try {
            if (flags.has('p')) this.vfs.mkdirp(this.abs(p), this.user)
            else this.vfs.mkdir(this.abs(p), this.user)
          } catch (e) {
            return fail((e as Error).message)
          }
        }
        return ''
      case 'rmdir':
      case 'rm':
        for (const p of rest) {
          try {
            const node = this.vfs.get(this.abs(p), false)
            if (!node && flags.has('f')) continue
            if (node?.type === 'dir' && !flags.has('r') && !flags.has('R') && cmd === 'rm')
              return fail(`cannot remove '${p}': Is a directory`)
            this.vfs.remove(this.abs(p), flags.has('r') || flags.has('R'))
          } catch (e) {
            return fail((e as Error).message)
          }
        }
        return ''
      case 'mv':
      case 'cp': {
        if (rest.length < 2) return fail('missing file operand')
        const dest = this.abs(rest[rest.length - 1])
        const destNode = this.vfs.get(dest)
        for (const p of rest.slice(0, -1)) {
          const src = this.abs(p)
          const target = destNode?.type === 'dir' ? `${dest}/${split(src).name}` : dest
          try {
            if (cmd === 'mv') this.vfs.rename(src, target)
            else {
              const node = this.vfs.get(src)
              if (!node?.data) return fail(`-r not specified; omitting directory '${p}'`)
              this.vfs.write(target, node.data, this.user, node.mode)
            }
          } catch (e) {
            return fail((e as Error).message)
          }
        }
        return ''
      }
      case 'head':
      case 'tail': {
        const nIdx = args.indexOf('-n')
        const numeric = args.find((a) => /^-\d+$/.test(a))
        const n = nIdx >= 0 ? Number(args[nIdx + 1]) : numeric ? Number(numeric.slice(1)) : 10
        const files = rest.filter((a) => a !== args[nIdx + 1] || nIdx < 0)
        const lines = (
          input !== null ? input : files.length ? readFile(files[files.length - 1]) : ''
        ).split('\n')
        if (lines[lines.length - 1] === '') lines.pop()
        return (cmd === 'head' ? lines.slice(0, n) : lines.slice(-n)).join('\n')
      }
      case 'wc': {
        const t = textOf()
        const lines = t ? t.split('\n').length - (t.endsWith('\n') ? 1 : 0) : 0
        if (flags.has('l')) return String(lines)
        return `${lines.toString().padStart(7)} ${t.split(/\s+/).filter(Boolean).length.toString().padStart(7)} ${t.length.toString().padStart(7)}`
      }
      case 'sort': {
        const lines = textOf().split('\n').filter(Boolean).sort()
        return (flags.has('r') ? lines.reverse() : lines).join('\n')
      }
      case 'uniq': {
        const out: string[] = []
        for (const l of textOf().split('\n')) if (l !== out[out.length - 1]) out.push(l)
        return out.join('\n')
      }
      case 'grep': {
        const pattern = rest[0]
        if (pattern === undefined) return fail('usage: grep [-ivcn] pattern [file]')
        let re: RegExp
        try {
          re = new RegExp(pattern, flags.has('i') ? 'i' : '')
        } catch {
          return fail('invalid regular expression')
        }
        const text = input !== null ? input : rest[1] ? readFile(rest[1]) : ''
        let lines = text.split('\n').filter((_, i, a) => i < a.length - 1 || a[i] !== '')
        lines = lines.filter((l) => re.test(visible(l)) !== flags.has('v'))
        if (flags.has('c')) return String(lines.length)
        const global = new RegExp(pattern, flags.has('i') ? 'gi' : 'g')
        return lines
          .map(
            (l, i) =>
              (flags.has('n') ? c('32', String(i + 1)) + ':' : '') +
              (flags.has('v') ? l : l.replace(global, (m) => c('1;31', m)))
          )
          .join('\n')
      }
      case 'whoami':
        return this.user
      case 'id':
        return `uid=1000(${this.user}) gid=1000(${this.user}) groups=1000(${this.user}),27(sudo),100(users)`
      case 'hostname':
        return this.host
      case 'uname':
        return flags.has('a')
          ? `Linux ${this.host} 6.8.0-45-generic #45-Ubuntu SMP PREEMPT_DYNAMIC x86_64 x86_64 x86_64 GNU/Linux`
          : flags.has('r')
            ? '6.8.0-45-generic'
            : 'Linux'
      case 'date':
        return new Date().toUTCString().replace('GMT', 'UTC')
      case 'uptime': {
        const up = Math.floor((Date.now() - this.bootTime) / 60000)
        const l = (hash(this.host) % 40) / 100
        return ` ${new Date().toTimeString().slice(0, 8)} up ${Math.floor(up / 1440)} days, ${Math.floor((up % 1440) / 60)}:${String(up % 60).padStart(2, '0')},  2 users,  load average: ${l.toFixed(2)}, ${(l + 0.04).toFixed(2)}, ${(l + 0.09).toFixed(2)}`
      }
      case 'df':
        return [
          'Filesystem      Size  Used Avail Use% Mounted on',
          'tmpfs           794M  1.4M  793M   1% /run',
          '/dev/sda2        78G   31G   44G  42% /',
          '/dev/sda1       511M  6.1M  505M   2% /boot/efi',
          this.role === 'db'
            ? '/dev/sdb1       200G  118G   72G  63% /var/lib/postgresql'
            : 'tmpfs           3.9G     0  3.9G   0% /dev/shm'
        ].join('\n')
      case 'free':
        return [
          '               total        used        free      shared  buff/cache   available',
          'Mem:            7936        2310        3105          12        2520        5391',
          'Swap:           2047           0        2047'
        ].join('\n')
      case 'ps':
        return this.ps(flags.has('a') || flags.has('e') || flags.has('x') || args.includes('aux'))
      case 'top':
        return this.top()
      case 'ip':
        return this.ip_(args)
      case 'ss':
      case 'netstat':
        return this.ss()
      case 'systemctl':
        return this.systemctl(args)
      case 'history':
        return this.history.map((h, i) => `${String(i + 1).padStart(5)}  ${h}`).join('\n')
      case 'env':
        return Object.entries(this.env)
          .filter(([k]) => /^[A-Z]/.test(k))
          .map(([k, v]) => `${k}=${v}`)
          .join('\n')
      case 'which':
        return rest
          .map((r) => (COMMAND_NAMES.includes(r) ? `/usr/bin/${r}` : ''))
          .filter(Boolean)
          .join('\n')
      case 'du':
        return rest.map((p) => `${flags.has('h') ? '48K' : '48'}\t${p}`).join('\n') || '48K\t.'
      case 'clear':
        io.clear()
        return ''
      case 'exit':
      case 'logout':
        this.exited = true
        io.exit()
        return ''
      case 'vim':
      case 'vi':
      case 'nano':
      case 'less':
      case 'more':
        return `${cmd}: full-screen programs are not available in the simulator (use cat / echo >)`
      case 'curl':
      case 'wget':
      case 'ssh':
      case 'scp':
        return `${cmd}: networking tools are disabled in simulated sessions`
      default:
        throw new Error(`${cmd}: command not found`)
    }
  }

  private ls(args: string[]): string {
    const flags = new Set(
      args.filter((a) => /^-[A-Za-z]+$/.test(a)).flatMap((a) => [...a.slice(1)])
    )
    const paths = args.filter((a) => !/^-[A-Za-z]+$/.test(a)).flatMap((a) => this.glob(a))
    if (!paths.length) paths.push('.')
    const blocks: string[] = []
    const errors: string[] = []
    const files: [string, VNode][] = []
    const dirs: [string, [string, VNode][]][] = []
    for (const p of paths) {
      const node = this.vfs.get(this.abs(p), false)
      if (!node) {
        errors.push(`ls: cannot access '${p}': No such file or directory`)
        continue
      }
      const resolved = node.type === 'link' && !flags.has('l') ? this.vfs.get(this.abs(p)) : node
      if (resolved?.type === 'dir' && !flags.has('d')) {
        const kids = [...resolved.children!.entries()].filter(
          ([n]) => flags.has('a') || !n.startsWith('.')
        )
        if (flags.has('a')) kids.unshift(['..', resolved], ['.', resolved])
        kids.sort((a, b) => a[0].localeCompare(b[0], undefined, { sensitivity: 'base' }))
        dirs.push([p, kids])
      } else files.push([split(this.abs(p)).name || p, node])
    }
    const render = (items: [string, VNode][]): string =>
      flags.has('l') ? this.longList(items, flags.has('h')) : this.columns(items)
    if (files.length) blocks.push(render(files))
    for (const [p, kids] of dirs) {
      const body = render(kids)
      blocks.push(
        (paths.length > 1 ? `${p}:\n` : '') +
          (flags.has('l') ? `total ${Math.ceil(kids.length * 4)}\n` : '') +
          body
      )
    }
    return [...errors, blocks.filter(Boolean).join('\n\n')].filter(Boolean).join('\n')
  }

  private colorName(name: string, node: VNode): string {
    if (node.type === 'dir') return c('1;34', name)
    if (node.type === 'link') return c('1;36', name)
    if (/\.(tar|gz|tgz|zip|bz2|xz)$/.test(name)) return c('1;31', name)
    if (node.mode & 0o111) return c('1;32', name)
    return name
  }

  private columns(items: [string, VNode][]): string {
    if (!items.length) return ''
    const width = Math.max(...items.map(([n]) => n.length)) + 2
    const cols = Math.max(1, Math.floor(this.cols / width))
    const rows = Math.ceil(items.length / cols)
    const lines: string[] = []
    for (let r = 0; r < rows; r++) {
      let line = ''
      for (let col = 0; col < cols; col++) {
        const item = items[col * rows + r]
        if (item) line += this.colorName(item[0], item[1]) + ' '.repeat(width - item[0].length)
      }
      lines.push(line.trimEnd())
    }
    return lines.join('\n')
  }

  private longList(items: [string, VNode][], humanSizes: boolean): string {
    const sizes = items.map(([, n]) =>
      humanSizes ? human(this.vfs.size(n)) : String(this.vfs.size(n))
    )
    const sw = Math.max(1, ...sizes.map((s) => s.length))
    return items
      .map(([name, node], i) => {
        const e = this.vfs.entry(name, node)
        const d = new Date(node.mtime)
        const recent = Date.now() - node.mtime < 180 * 86_400_000
        const when = `${MONTHS[d.getMonth()]} ${String(d.getDate()).padStart(2)} ${recent ? d.toTimeString().slice(0, 5) : ' ' + d.getFullYear()}`
        const nlink =
          node.type === 'dir'
            ? 2 + [...(node.children?.values() ?? [])].filter((x) => x.type === 'dir').length
            : 1
        const link = node.type === 'link' ? ` -> ${node.target}` : ''
        return `${e.mode} ${String(nlink).padStart(2)} ${node.owner.padEnd(6)} ${node.owner.padEnd(6)} ${sizes[i].padStart(sw)} ${when} ${this.colorName(name, node)}${link}`
      })
      .join('\n')
  }

  private ps(all: boolean): string {
    const rows = [
      ['root', 1, 0.0, 0.3, 'S', '/sbin/init splash'],
      ['root', 455, 0.0, 0.2, 'Ss', '/lib/systemd/systemd-resolved'],
      ['root', 812, 0.0, 0.1, 'Ss', 'sshd: /usr/sbin/sshd -D [listener]'],
      ['root', 910, 0.0, 0.0, 'Ss', '/usr/sbin/cron -f'],
      ...(this.role === 'web'
        ? ([
            ['root', 701, 0.0, 0.1, 'Ss', 'nginx: master process /usr/sbin/nginx'],
            ['www-data', 702, 0.2, 0.4, 'S', 'nginx: worker process']
          ] as const)
        : []),
      ...(this.role === 'db'
        ? ([
            [
              'postgres',
              941,
              0.4,
              2.1,
              'Ss',
              '/usr/lib/postgresql/16/bin/postgres -D /var/lib/postgresql/16/main'
            ],
            ['postgres', 977, 0.1, 0.6, 'Ss', 'postgres: checkpointer']
          ] as const)
        : []),
      [this.user, 2201, 0.0, 0.1, 'Ss', 'sshd: ' + this.user + '@pts/0'],
      [this.user, 2210, 0.0, 0.1, 'Ss', '-bash'],
      [this.user, 2999, 0.0, 0.0, 'R+', 'ps aux']
    ]
    const header = 'USER         PID %CPU %MEM    VSZ   RSS TTY      STAT START   TIME COMMAND'
    const sel = all ? rows : rows.filter((r) => r[0] === this.user)
    return [
      header,
      ...sel.map(
        (r) =>
          `${String(r[0]).padEnd(10)} ${String(r[1]).padStart(5)} ${Number(r[2]).toFixed(1).padStart(4)} ${Number(r[3]).toFixed(1).padStart(4)} ${String(12_000 + Number(r[1]) * 7).padStart(6)} ${String(3200 + Number(r[1]) * 3).padStart(5)} ?        ${String(r[4]).padEnd(4)} Oct12   0:0${Number(r[1]) % 9} ${r[5]}`
      )
    ].join('\n')
  }

  private top(): string {
    const t = new Date().toTimeString().slice(0, 8)
    const l = (hash(this.host) % 40) / 100
    const lines = [
      `top - ${t} up ${Math.floor((Date.now() - this.bootTime) / 86_400_000)} days,  2 users,  load average: ${l.toFixed(2)}, ${(l + 0.04).toFixed(2)}, ${(l + 0.09).toFixed(2)}`,
      'Tasks: 112 total,   1 running, 111 sleeping,   0 stopped,   0 zombie',
      '%Cpu(s):  2.3 us,  0.7 sy,  0.0 ni, 96.8 id,  0.1 wa,  0.0 hi,  0.1 si,  0.0 st',
      'MiB Mem :   7936.0 total,   3105.2 free,   2310.4 used,   2520.4 buff/cache',
      'MiB Swap:   2048.0 total,   2047.0 free,      0.0 used.   5391.2 avail Mem',
      '',
      c(
        '7',
        '    PID USER      PR  NI    VIRT    RES    SHR S  %CPU  %MEM     TIME+ COMMAND            '
      ),
      this.role === 'db'
        ? '    941 postgres  20   0  214312  58120  52044 S   0.7   0.7   2:31.08 postgres'
        : '    702 www-data  20   0   55212   6120   4420 S   0.3   0.1   0:12.40 nginx',
      '    812 root      20   0   15440   9020   7520 S   0.0   0.1   0:01.12 sshd',
      '      1 root      20   0  167340  12900   8420 S   0.0   0.2   0:08.77 systemd'
    ]
    return lines.join('\n')
  }

  private ip_(args: string[]): string {
    const sub = args[0] ?? 'a'
    if (/^r/.test(sub)) {
      const gw = this.ip.replace(/\.\d+$/, '.1')
      return `default via ${gw} dev eth0 proto static\n${this.ip.replace(/\.\d+$/, '.0')}/24 dev eth0 proto kernel scope link src ${this.ip}`
    }
    const mac =
      '52:54:00:' +
      (hash(this.host) % 0xffffff)
        .toString(16)
        .padStart(6, '0')
        .replace(/(..)(..)(..)/, '$1:$2:$3')
    return [
      '1: ' +
        c('1', 'lo') +
        ': <LOOPBACK,UP,LOWER_UP> mtu 65536 qdisc noqueue state UNKNOWN group default qlen 1000',
      '    link/loopback 00:00:00:00:00:00 brd 00:00:00:00:00:00',
      '    inet 127.0.0.1/8 scope host lo',
      '2: ' +
        c('1', 'eth0') +
        ': <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 1500 qdisc fq_codel state UP group default qlen 1000',
      `    link/ether ${mac} brd ff:ff:ff:ff:ff:ff`,
      `    inet ${this.ip}/24 brd ${this.ip.replace(/\.\d+$/, '.255')} scope global eth0`
    ].join('\n')
  }

  private ss(): string {
    const ports: [string, number][] = [['sshd', 22]]
    if (this.role === 'web') ports.push(['nginx', 80], ['nginx', 443])
    if (this.role === 'db') ports.push(['postgres', 5432])
    return [
      'Netid State  Recv-Q Send-Q Local Address:Port  Peer Address:Port Process',
      ...ports.map(
        ([p, port]) =>
          `tcp   LISTEN 0      128          0.0.0.0:${String(port).padEnd(5)}      0.0.0.0:*     users:(("${p}",pid=${700 + (port % 300)},fd=3))`
      ),
      `tcp   ESTAB  0      0        ${this.ip}:22     10.20.0.50:51522 users:(("sshd",pid=2201,fd=4))`
    ].join('\n')
  }

  private serviceList(): string[] {
    return [
      'ssh',
      'cron',
      'systemd-resolved',
      ...(this.role === 'web' ? ['nginx'] : []),
      ...(this.role === 'db' ? ['postgresql'] : [])
    ]
  }

  private systemctl(args: string[]): string {
    const [verb, unitRaw] = args
    const unit = (unitRaw ?? '').replace(/\.service$/, '')
    if (!verb || verb === 'list-units') {
      return [
        'UNIT                     LOAD   ACTIVE SUB     DESCRIPTION',
        ...this.serviceList().map(
          (s) => `${(s + '.service').padEnd(24)} loaded active running ${s}`
        )
      ].join('\n')
    }
    if (!unit) throw new Error('systemctl: missing unit name')
    if (!this.serviceList().includes(unit))
      throw new Error(`Unit ${unit}.service could not be found.`)
    if (verb === 'status') {
      const pid = 600 + (hash(unit) % 400)
      return [
        `${c('1;32', '●')} ${unit}.service - ${unit} service`,
        `     Loaded: loaded (/lib/systemd/system/${unit}.service; enabled; preset: enabled)`,
        `     Active: ${c('1;32', 'active (running)')} since ${new Date(this.bootTime + 60_000).toUTCString().slice(0, 25)}; ${Math.floor((Date.now() - this.bootTime) / 86_400_000)} days ago`,
        `   Main PID: ${pid} (${unit})`,
        '      Tasks: 3 (limit: 4557)',
        '     Memory: 8.2M',
        `     CGroup: /system.slice/${unit}.service`,
        `             └─${pid} ${unit}`
      ].join('\n')
    }
    return ''
  }

  // ---- streaming commands -------------------------------------------------

  private resolve(target: string): string | null {
    if (/^\d+\.\d+\.\d+\.\d+$/.test(target)) return target
    if (target === 'localhost') return '127.0.0.1'
    const hosts = this.vfs.get('/etc/hosts')?.data?.toString() ?? ''
    for (const line of hosts.split('\n')) {
      const [addr, ...names] = line.trim().split(/\s+/)
      if (names.includes(target)) return addr
    }
    return null
  }

  private every(ms: number, tick: (n: number) => boolean | void): () => void {
    let n = 0
    const timer = setInterval(() => {
      if (tick(++n) === false) clearInterval(timer)
    }, ms)
    return () => clearInterval(timer)
  }

  private stream(argv: string[], io: IO, done: () => void): void {
    const [cmd, ...args] = argv
    const finish = (): void => {
      this.stop = null
      done()
    }

    if (cmd === 'ping') {
      const cIdx = args.indexOf('-c')
      const count = cIdx >= 0 ? Number(args[cIdx + 1]) : Infinity
      const target = args.filter((a, i) => !a.startsWith('-') && args[i - 1] !== '-c').pop()
      if (!target) {
        io.write('ping: usage error: Destination address required\n')
        return finish()
      }
      const addr = this.resolve(target)
      if (!addr) {
        io.write(`ping: ${target}: Name or service not known\n`)
        return finish()
      }
      const local = addr.startsWith('10.20.') || addr.startsWith('127.')
      const base = local ? 0.35 : 14 + (hash(addr) % 20)
      const times: number[] = []
      const label = target === addr ? addr : `${target} (${addr})`
      io.write(`PING ${target} (${addr}) 56(84) bytes of data.\n`)
      const summary = (): void => {
        const avg = times.reduce((a, b) => a + b, 0) / (times.length || 1)
        io.write(
          `\n--- ${target} ping statistics ---\n${times.length} packets transmitted, ${times.length} received, 0% packet loss, time ${Math.max(0, times.length - 1) * 1000}ms\n` +
            (times.length
              ? `rtt min/avg/max/mdev = ${Math.min(...times).toFixed(3)}/${avg.toFixed(3)}/${Math.max(...times).toFixed(3)}/${(Math.max(...times) - Math.min(...times)).toFixed(3)} ms\n`
              : '')
        )
      }
      let clear: () => void = () => {}
      const send = (n: number): boolean => {
        const t = base * (0.9 + Math.random() * 0.25)
        times.push(t)
        io.write(
          `64 bytes from ${label}: icmp_seq=${n} ttl=${local ? 64 : 57} time=${t.toFixed(3)} ms\n`
        )
        if (n >= count) {
          clear()
          summary()
          finish()
          return false
        }
        return true
      }
      if (!send(1)) return
      clear = this.every(1000, (n) => send(n + 1))
      this.stop = () => {
        clear()
        summary()
      }
      return
    }

    if (cmd === 'traceroute') {
      const target = args.find((a) => !a.startsWith('-'))
      const addr = target ? this.resolve(target) : null
      if (!target || !addr) {
        io.write(`traceroute: unknown host ${target ?? ''}\n`)
        return finish()
      }
      const hops = [
        `${this.ip.replace(/\.\d+$/, '.1')}`,
        '10.20.255.1',
        '198.51.100.1',
        '203.0.113.17',
        addr
      ]
      io.write(`traceroute to ${target} (${addr}), 30 hops max, 60 byte packets\n`)
      const clear = this.every(450, (n) => {
        const t = () => (n * 2.1 + Math.random() * 1.5).toFixed(3)
        io.write(`${String(n).padStart(2)}  ${hops[n - 1]}  ${t()} ms  ${t()} ms  ${t()} ms\n`)
        if (n >= hops.length) {
          finish()
          return false
        }
        return true
      })
      this.stop = clear
      return
    }

    // tail -f, journalctl -f
    const follow = args.includes('-f') || cmd === 'journalctl'
    const file = args.find((a) => !a.startsWith('-')) ?? '/var/log/syslog'
    const node = cmd === 'tail' ? this.vfs.get(this.abs(file)) : this.vfs.get('/var/log/syslog')
    if (!node?.data) {
      io.write(`tail: cannot open '${file}' for reading: No such file or directory\n`)
      return finish()
    }
    const lines = node.data.toString().split('\n').filter(Boolean)
    io.write(lines.slice(-10).join('\n') + '\n')
    if (!follow) return finish()
    const live = [
      `sshd[${2300}]: Connection closed by 10.20.0.50 port 51530 [preauth]`,
      'kernel: [UFW BLOCK] IN=eth0 SRC=203.0.113.9 DPT=23 PROTO=TCP',
      'CRON[2410]: (root) CMD (run-parts /etc/cron.hourly)',
      'systemd[1]: Starting Daily apt download activities...',
      'sshd[2311]: Failed password for invalid user test from 198.51.100.23 port 40122 ssh2'
    ]
    this.stop = this.every(1100, (n) => {
      const ts = new Date().toLocaleString('en-US', {
        month: 'short',
        day: '2-digit',
        hour: '2-digit',
        minute: '2-digit',
        second: '2-digit',
        hour12: false
      })
      io.write(`${ts} ${this.host} ${live[n % live.length]}\n`)
    })
  }
}

const STREAMING = new Set(['ping', 'traceroute', 'tail', 'journalctl'])

export const COMMAND_NAMES = [
  'cat',
  'cd',
  'clear',
  'cp',
  'date',
  'df',
  'du',
  'echo',
  'env',
  'exit',
  'free',
  'grep',
  'head',
  'help',
  'history',
  'hostname',
  'id',
  'ip',
  'journalctl',
  'll',
  'ls',
  'mkdir',
  'mv',
  'ping',
  'ps',
  'pwd',
  'rm',
  'rmdir',
  'sort',
  'ss',
  'sudo',
  'systemctl',
  'tail',
  'top',
  'touch',
  'traceroute',
  'uname',
  'uniq',
  'uptime',
  'wc',
  'which',
  'whoami'
]
