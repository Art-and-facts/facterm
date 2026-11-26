import type { WebContents } from 'electron'
import type { SessionProfile } from '../../shared/types'
import type { FileBackend } from '../fs/backend'
import { makeEmitter, type LiveSession } from '../sessions'
import { createSimBackend } from './simFs'
import { LinuxShell } from './linux'
import { CiscoCli } from './cisco'
import type { VFS } from './vfs'

/** What a simulated device (Linux shell, Cisco CLI) must provide. */
export interface Interpreter {
  banner(): string
  /** May contain ANSI colours. */
  prompt(): string
  /** Runs a line. Must call io.end() exactly once, possibly after a delay. */
  run(line: string, io: IO): void
  /** Ctrl+C while a command is running. */
  interrupt(): void
  /** Completion candidates for the word being typed. */
  complete(line: string): { start: number; options: string[] }
  vfs?: VFS
  setSize(cols: number): void
}

export interface IO {
  /** Plain "\n" is converted to CRLF for the terminal. */
  write(text: string): void
  end(): void
  exit(): void
  clear(): void
}

const ANSI = /\x1b\[[0-9;]*m/g
export const visible = (s: string): string => s.replace(ANSI, '')
const toTty = (s: string): string => s.replace(/\r?\n/g, '\r\n')

function commonPrefix(items: string[]): string {
  return items.reduce((a, b) => {
    let i = 0
    while (i < a.length && a[i] === b[i]) i++
    return a.slice(0, i)
  })
}

export function openSim(
  sessionId: string,
  profile: SessionProfile,
  sender: WebContents,
  cols: number
): LiveSession {
  const out = makeEmitter(sender, sessionId)
  const shell: Interpreter =
    profile.flavor === 'cisco' ? new CiscoCli(profile) : new LinuxShell(profile)
  shell.setSize(cols)

  let buf = ''
  let pos = 0
  let busy = false
  let closed = false
  let esc: string | null = null
  const history: string[] = []
  let histIdx = 0

  const io: IO = {
    write: (t) => !closed && out.data(toTty(t)),
    end: () => {
      busy = false
      prompt()
    },
    exit: () => {
      closed = true
      out.data('\r\nlogout\r\n')
      out.status('closed')
    },
    clear: () => out.data('\x1b[2J\x1b[3J\x1b[H')
  }

  const prompt = (): void => {
    if (closed) return
    buf = ''
    pos = 0
    out.data(shell.prompt())
  }

  /** Repaint the edit line and park the cursor at `pos`. */
  const redraw = (): void => {
    out.data(`\r\x1b[2K${shell.prompt()}${buf}`)
    const back = buf.length - pos
    if (back > 0) out.data(`\x1b[${back}D`)
  }

  const submit = (): void => {
    const line = buf
    out.data('\r\n')
    if (line.trim()) {
      if (history[history.length - 1] !== line) history.push(line)
    }
    histIdx = history.length
    if (!line.trim()) return prompt()
    busy = true
    shell.run(line, io)
  }

  const complete = (): void => {
    const { start, options } = shell.complete(buf.slice(0, pos))
    if (!options.length) return
    if (options.length === 1) {
      const add = options[0] + (options[0].endsWith('/') ? '' : ' ')
      buf = buf.slice(0, start) + add + buf.slice(pos)
      pos = start + add.length
      return redraw()
    }
    const prefix = commonPrefix(options)
    if (prefix.length > pos - start) {
      buf = buf.slice(0, start) + prefix + buf.slice(pos)
      pos = start + prefix.length
      return redraw()
    }
    out.data('\r\n' + options.join('  ') + '\r\n')
    redraw()
  }

  const handleKey = (ch: string): void => {
    switch (ch) {
      case '\r':
      case '\n':
        return submit()
      case '\x7f':
      case '\b':
        if (pos > 0) {
          buf = buf.slice(0, pos - 1) + buf.slice(pos)
          pos--
          redraw()
        }
        return
      case '\x03':
        out.data('^C\r\n')
        shell.interrupt()
        busy = false
        return prompt()
      case '\x04':
        if (!buf) {
          io.write('logout\n')
          return io.exit()
        }
        return
      case '\x0c':
        io.clear()
        return redraw()
      case '\x15':
        buf = buf.slice(pos)
        pos = 0
        return redraw()
      case '\x01':
        pos = 0
        return redraw()
      case '\x05':
        pos = buf.length
        return redraw()
      case '\x0b':
        buf = buf.slice(0, pos)
        return redraw()
      case '\x17': {
        const left = buf.slice(0, pos).replace(/\s+$/, '')
        const cut = left.lastIndexOf(' ') + 1
        buf = buf.slice(0, cut) + buf.slice(pos)
        pos = cut
        return redraw()
      }
      case '\t':
        return complete()
      default:
        if (ch >= ' ') {
          buf = buf.slice(0, pos) + ch + buf.slice(pos)
          pos++
          if (pos === buf.length) out.data(ch)
          else redraw()
        }
    }
  }

  const handleEscape = (seq: string): void => {
    const hist = (dir: number): void => {
      if (!history.length) return
      histIdx = Math.max(0, Math.min(history.length, histIdx + dir))
      buf = history[histIdx] ?? ''
      pos = buf.length
      redraw()
    }
    if (seq === '[A') hist(-1)
    else if (seq === '[B') hist(1)
    else if (seq === '[C' && pos < buf.length) (pos++, out.data('\x1b[C'))
    else if (seq === '[D' && pos > 0) (pos--, out.data('\x1b[D'))
    else if (seq === '[H' || seq === '[1~') ((pos = 0), redraw())
    else if (seq === '[F' || seq === '[4~') ((pos = buf.length), redraw())
    else if (seq === '[3~' && pos < buf.length) {
      buf = buf.slice(0, pos) + buf.slice(pos + 1)
      redraw()
    }
  }

  // Connect after a short delay so the "connecting" state is visible.
  const boot = setTimeout(() => {
    out.status('connected')
    out.data(toTty(shell.banner()))
    prompt()
  }, 350)
  out.status('connecting')

  let fsBackend: FileBackend | null = null
  return {
    write: (data) => {
      if (closed) return
      for (const ch of data) {
        if (esc !== null) {
          esc += ch
          if (esc.length === 1 && ch !== '[' && ch !== 'O') {
            esc = null // Alt+key: ignore
          } else if (esc.length >= 2 && /[@-~]/.test(ch)) {
            const seq = esc.replace(/^O/, '[')
            esc = null
            if (!busy) handleEscape(seq)
          }
        } else if (ch === '\x1b') {
          esc = ''
        } else if (!busy || ch === '\x03') {
          handleKey(ch)
        }
      }
    },
    resize: (c) => shell.setSize(c),
    close: () => {
      closed = true
      clearTimeout(boot)
      shell.interrupt()
    },
    backend: async () => {
      if (!shell.vfs) return null
      fsBackend ??= createSimBackend(shell.vfs, profile.username || 'admin')
      return fsBackend
    }
  }
}
