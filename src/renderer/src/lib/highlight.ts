import type { IDecoration, IDisposable, IMarker, Terminal } from '@xterm/xterm'

/**
 * Syntax colouring for terminal output (IPs, MACs, error/OK keywords,
 * timestamps), like MobaXterm's highlighter. It never rewrites the byte
 * stream: it overlays xterm decorations on finished lines, and only on
 * cells the program left at the default foreground, so real colours from
 * `ls`, `grep`, prompts and so on always win. Disabled on the alternate
 * screen (vim, top, less) where lines are constantly rewritten.
 */
const C = {
  ip: '#5fb3c9',
  mac: '#5fb3c9',
  error: '#e5766d',
  warn: '#d6a444',
  ok: '#6fbf8a',
  time: '#8a94a0'
}

const RULES: { re: RegExp; color: string }[] = [
  { re: /\b\d{1,3}(?:\.\d{1,3}){3}(?:\/\d{1,2})?(?::\d{1,5})?\b/g, color: C.ip },
  { re: /\b[0-9a-f]{2}(?::[0-9a-f]{2}){5}\b/gi, color: C.mac },
  {
    re: /\b(?:error|failed|failure|denied|refused|fatal|critical|panic|unreachable|timed out|timeout|down|invalid|not found)\b/gi,
    color: C.error
  },
  { re: /\b(?:warn(?:ing)?|deprecated|blocked)\b/gi, color: C.warn },
  {
    re: /\b(?:OK|success(?:ful(?:ly)?)?|running|connected|established|listening|LISTEN|active|enabled|accepted|up(?=\s+(?:up|down)\b|\s*$))\b/g,
    color: C.ok
  },
  { re: /\b\d{2}:\d{2}:\d{2}(?:\.\d+)?\b/g, color: C.time }
]

const MAX_LINE = 400

export interface Highlighter {
  setEnabled: (on: boolean) => void
  dispose: () => void
}

export function attachHighlighter(term: Terminal, enabled: boolean): Highlighter {
  let on = enabled
  const live = new Set<IDecoration>()
  let cursorMark: IMarker | null = null
  let raf = 0
  const subs: IDisposable[] = []

  const clearAll = (): void => {
    live.forEach((d) => d.dispose())
    live.clear()
    cursorMark?.dispose()
    cursorMark = null
  }

  const scan = (): void => {
    raf = 0
    const buf = term.buffer.active
    if (!on || buf.type === 'alternate') return
    const cursorAbs = buf.baseY + buf.cursorY
    // Resume just after the last line we finished, or from the top.
    let start = cursorMark && !cursorMark.isDisposed ? cursorMark.line + 1 : 0
    // Never scan an unbounded backlog at once; the visible part matters most.
    start = Math.max(start, cursorAbs - 600)
    for (let y = start; y < cursorAbs; y++) {
      const line = buf.getLine(y)
      if (!line) continue
      const text = line.translateToString(true)
      if (!text || text.length > MAX_LINE) continue
      for (const { re, color } of RULES) {
        re.lastIndex = 0
        let m: RegExpExecArray | null
        while ((m = re.exec(text))) {
          if (!m[0]) {
            re.lastIndex++
            continue
          }
          const cell = line.getCell(m.index)
          if (!cell || !cell.isFgDefault()) continue
          const marker = term.registerMarker(y - cursorAbs)
          if (!marker) continue
          const deco = term.registerDecoration({
            marker,
            x: m.index,
            width: m[0].length,
            foregroundColor: color
          })
          if (deco) {
            live.add(deco)
            deco.onDispose(() => live.delete(deco))
          }
        }
      }
    }
    cursorMark?.dispose()
    cursorMark = term.registerMarker(-1) ?? null
  }

  const schedule = (): void => {
    if (!raf) raf = requestAnimationFrame(scan)
  }
  subs.push(term.onWriteParsed(schedule))

  return {
    setEnabled(next) {
      on = next
      if (!on) clearAll()
      else {
        clearAll()
        schedule()
      }
    },
    dispose() {
      cancelAnimationFrame(raf)
      subs.forEach((s) => s.dispose())
      clearAll()
    }
  }
}
