import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { create } from 'zustand'
import { cn } from '@renderer/lib/utils'

export type MenuItem =
  | { separator: true }
  | {
      separator?: false
      label: string
      onClick?: () => void
      disabled?: boolean
      danger?: boolean
      shortcut?: string
    }

interface MenuState {
  open: { x: number; y: number; items: MenuItem[] } | null
}

const useMenu = create<MenuState>(() => ({ open: null }))

export function showMenu(
  e: { clientX: number; clientY: number; preventDefault: () => void; stopPropagation: () => void },
  items: MenuItem[]
): void {
  e.preventDefault()
  e.stopPropagation()
  useMenu.setState({ open: { x: e.clientX, y: e.clientY, items } })
}

const close = (): void => useMenu.setState({ open: null })

export function ContextMenuHost(): React.JSX.Element | null {
  const open = useMenu((s) => s.open)
  const ref = useRef<HTMLDivElement>(null)
  const [pos, setPos] = useState({ x: 0, y: 0 })
  const [index, setIndex] = useState(-1)

  useLayoutEffect(() => {
    if (!open || !ref.current) return
    const r = ref.current.getBoundingClientRect()
    setPos({
      x: Math.min(open.x, window.innerWidth - r.width - 4),
      y: Math.min(open.y, window.innerHeight - r.height - 4)
    })
    setIndex(-1)
  }, [open])

  useEffect(() => {
    if (!open) return
    const actionable = open.items
      .map((it, i) => ({ it, i }))
      .filter(({ it }) => !it.separator && !('disabled' in it && it.disabled))
      .map(({ i }) => i)
    const onKey = (e: KeyboardEvent): void => {
      if (e.key === 'Escape') return close()
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
        e.preventDefault()
        setIndex((cur) => {
          const at = actionable.indexOf(cur)
          const next = e.key === 'ArrowDown' ? at + 1 : at - 1
          return actionable[(next + actionable.length) % actionable.length]
        })
      } else if (e.key === 'Enter') {
        const it = open.items[index]
        if (it && !it.separator && !it.disabled) {
          close()
          it.onClick?.()
        }
      }
    }
    const away = (e: MouseEvent): void => {
      if (!ref.current?.contains(e.target as Node)) close()
    }
    window.addEventListener('keydown', onKey, true)
    window.addEventListener('mousedown', away, true)
    window.addEventListener('blur', close)
    window.addEventListener('wheel', close, { passive: true })
    return () => {
      window.removeEventListener('keydown', onKey, true)
      window.removeEventListener('mousedown', away, true)
      window.removeEventListener('blur', close)
      window.removeEventListener('wheel', close)
    }
  }, [open, index])

  if (!open) return null
  return (
    <div
      ref={ref}
      className="fixed z-[100] min-w-44 rounded-md border border-border bg-card py-1 text-sm shadow-xl shadow-black/40"
      style={{ left: pos.x, top: pos.y }}
      onContextMenu={(e) => e.preventDefault()}
    >
      {open.items.map((it, i) =>
        it.separator ? (
          <div key={i} className="my-1 border-t border-border" />
        ) : (
          <button
            key={i}
            disabled={it.disabled}
            onMouseEnter={() => setIndex(i)}
            onClick={() => {
              close()
              it.onClick?.()
            }}
            className={cn(
              'flex w-full items-center justify-between gap-6 px-3 py-1 text-left disabled:opacity-40',
              i === index && 'bg-primary/20',
              it.danger && 'text-destructive'
            )}
          >
            <span>{it.label}</span>
            {it.shortcut && (
              <span className="font-mono text-2xs text-muted-foreground">{it.shortcut}</span>
            )}
          </button>
        )
      )}
    </div>
  )
}
