import { useEffect, useRef, useState } from 'react'
import { create } from 'zustand'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle
} from '@renderer/components/ui/dialog'
import { Button } from '@renderer/components/ui/button'
import { Input } from '@renderer/components/ui/input'

type Pending =
  | {
      kind: 'confirm'
      title: string
      message?: string
      confirmLabel: string
      danger: boolean
      resolve: (v: boolean) => void
    }
  | {
      kind: 'prompt'
      title: string
      label: string
      initial: string
      resolve: (v: string | null) => void
    }

const useDialogs = create<{ pending: Pending | null }>(() => ({ pending: null }))

export function confirmDialog(opts: {
  title: string
  message?: string
  confirmLabel?: string
  danger?: boolean
}): Promise<boolean> {
  return new Promise((resolve) =>
    useDialogs.setState({
      pending: { kind: 'confirm', confirmLabel: 'OK', danger: false, ...opts, resolve }
    })
  )
}

export function promptDialog(opts: {
  title: string
  label: string
  initial?: string
}): Promise<string | null> {
  return new Promise((resolve) =>
    useDialogs.setState({ pending: { kind: 'prompt', initial: '', ...opts, resolve } })
  )
}

export function DialogHost(): React.JSX.Element | null {
  const pending = useDialogs((s) => s.pending)
  const [value, setValue] = useState('')
  const input = useRef<HTMLInputElement>(null)

  useEffect(() => {
    if (pending?.kind === 'prompt') setValue(pending.initial)
  }, [pending])

  if (!pending) return null
  const finish = (result: boolean | string | null): void => {
    useDialogs.setState({ pending: null })
    if (pending.kind === 'confirm') pending.resolve(Boolean(result))
    else pending.resolve(typeof result === 'string' ? result : null)
  }

  return (
    <Dialog
      open
      onOpenChange={(open) => !open && finish(pending.kind === 'confirm' ? false : null)}
    >
      <DialogContent
        className="max-w-sm"
        onOpenAutoFocus={(e) => {
          if (pending.kind === 'prompt') {
            e.preventDefault()
            input.current?.select()
          }
        }}
      >
        <DialogTitle>{pending.title}</DialogTitle>
        {pending.kind === 'confirm' ? (
          <>
            <DialogDescription className="mt-2 whitespace-pre-line text-xs text-muted-foreground">
              {pending.message}
            </DialogDescription>
            <div className="mt-4 flex justify-end gap-2">
              <Button size="sm" variant="outline" onClick={() => finish(false)}>
                Cancel
              </Button>
              <Button
                size="sm"
                variant={pending.danger ? 'destructive' : 'default'}
                onClick={() => finish(true)}
                autoFocus
              >
                {pending.confirmLabel}
              </Button>
            </div>
          </>
        ) : (
          <form
            className="mt-3 space-y-3"
            onSubmit={(e) => {
              e.preventDefault()
              if (value.trim()) finish(value.trim())
            }}
          >
            <DialogDescription className="sr-only">{pending.label}</DialogDescription>
            <label className="block space-y-1 text-xs text-muted-foreground">
              {pending.label}
              <Input
                ref={input}
                autoFocus
                value={value}
                onChange={(e) => setValue(e.target.value)}
              />
            </label>
            <div className="flex justify-end gap-2">
              <Button type="button" size="sm" variant="outline" onClick={() => finish(null)}>
                Cancel
              </Button>
              <Button type="submit" size="sm" disabled={!value.trim()}>
                OK
              </Button>
            </div>
          </form>
        )}
      </DialogContent>
    </Dialog>
  )
}
