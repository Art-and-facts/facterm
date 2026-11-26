import { useEffect, useState } from 'react'
import { FlaskConical, KeyRound, Server, SquareTerminal } from 'lucide-react'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle
} from '@renderer/components/ui/dialog'
import { Button } from '@renderer/components/ui/button'
import { Input } from '@renderer/components/ui/input'
import { Label } from '@renderer/components/ui/label'
import { useWorkspace } from '@renderer/store/workspace'
import { cn } from '@renderer/lib/utils'
import {
  TAG_COLORS,
  type AuthMethod,
  type SessionProfile,
  type SessionType
} from '../../../shared/types'

const TYPES: {
  id: SessionType
  label: string
  icon: typeof Server
  hint: string
  real: boolean
}[] = [
  {
    id: 'ssh',
    label: 'SSH',
    icon: Server,
    real: true,
    hint: 'A real SSH connection, with SFTP file browsing.'
  },
  {
    id: 'local',
    label: 'Local shell',
    icon: SquareTerminal,
    real: true,
    hint: 'A real shell on this computer.'
  },
  {
    id: 'sim',
    label: 'Simulated',
    icon: FlaskConical,
    real: false,
    hint: 'A fake device that runs inside this app. No network connection is made.'
  }
]

function blank(draft?: Partial<SessionProfile>): SessionProfile {
  return {
    id: crypto.randomUUID(),
    name: '',
    type: 'ssh',
    folder: '',
    host: '',
    port: 22,
    username: '',
    authMethod: 'password',
    flavor: 'linux',
    ...draft
  }
}

export default function SessionDialog(): React.JSX.Element | null {
  const dialog = useWorkspace((s) => s.ui.sessionDialog)
  const folders = useWorkspace((s) => s.folders)
  const saveProfile = useWorkspace((s) => s.saveProfile)
  const openProfile = useWorkspace((s) => s.openProfile)
  const setUi = useWorkspace((s) => s.setUi)
  const [form, setForm] = useState<SessionProfile>(blank())

  useEffect(() => {
    if (dialog) setForm(dialog.profile ? { ...dialog.profile } : blank(dialog.draft))
  }, [dialog])

  if (!dialog) return null
  const editing = dialog.profile !== null
  const patch = (p: Partial<SessionProfile>): void => setForm((f) => ({ ...f, ...p }))
  const close = (): void => setUi({ sessionDialog: null })

  const needsHost = form.type !== 'local'
  const valid =
    form.name.trim() !== '' &&
    (!needsHost || form.host.trim() !== '') &&
    (form.type !== 'ssh' || form.username.trim() !== '') &&
    (form.authMethod !== 'privateKey' || form.type !== 'ssh' || !!form.privateKeyPath)

  const submit = (connect: boolean): void => {
    if (!valid) return
    const profile: SessionProfile = {
      ...form,
      name: form.name.trim(),
      host: form.host.trim(),
      folder: form.folder
        .split('/')
        .map((s) => s.trim())
        .filter(Boolean)
        .join('/'),
      flavor: form.type === 'sim' ? (form.flavor ?? 'linux') : undefined
    }
    saveProfile(profile)
    close()
    if (connect) openProfile(profile)
  }

  const typeInfo = TYPES.find((t) => t.id === form.type)!

  return (
    <Dialog open onOpenChange={(open) => !open && close()}>
      <DialogContent className="max-w-lg">
        <DialogTitle>{editing ? 'Edit session' : 'New session'}</DialogTitle>
        <DialogDescription className="sr-only">Configure a saved session</DialogDescription>

        <form
          className="mt-3 space-y-3"
          onSubmit={(e) => {
            e.preventDefault()
            submit(true)
          }}
        >
          <div className="grid grid-cols-3 gap-1">
            {TYPES.map((t) => (
              <button
                key={t.id}
                type="button"
                onClick={() =>
                  patch({
                    type: t.id,
                    port: t.id === 'ssh' ? 22 : form.port,
                    color: t.id === 'sim' && !form.color ? 'amber' : form.color
                  })
                }
                className={cn(
                  'flex items-center justify-center gap-1.5 rounded-sm border px-2 py-1.5 text-sm',
                  form.type === t.id
                    ? 'border-primary bg-primary/15 text-foreground'
                    : 'border-border text-muted-foreground hover:bg-accent'
                )}
              >
                <t.icon className="h-3.5 w-3.5" /> {t.label}
              </button>
            ))}
          </div>
          <p
            className={cn(
              'rounded-sm border px-2 py-1 text-xs',
              typeInfo.real
                ? 'border-border text-muted-foreground'
                : 'border-warning/50 bg-warning/10 text-warning'
            )}
          >
            {typeInfo.real ? 'REAL · ' : 'SIMULATED · '}
            {typeInfo.hint}
          </p>

          <div className="grid grid-cols-[1fr_1fr] gap-2">
            <Field label="Name">
              <Input
                autoFocus
                value={form.name}
                onChange={(e) => patch({ name: e.target.value })}
                placeholder="core-router-1"
              />
            </Field>
            <Field label="Folder">
              <Input
                list="session-folders"
                value={form.folder}
                onChange={(e) => patch({ folder: e.target.value })}
                placeholder="Production/EU  (optional)"
              />
              <datalist id="session-folders">
                {folders.map((f) => (
                  <option key={f} value={f} />
                ))}
              </datalist>
            </Field>
          </div>

          {needsHost && (
            <div className="grid grid-cols-[1fr_72px_1fr] gap-2">
              <Field label={form.type === 'sim' ? 'Address (display only)' : 'Host'}>
                <Input
                  className="font-mono"
                  value={form.host}
                  onChange={(e) => patch({ host: e.target.value })}
                  placeholder="10.0.0.1"
                />
              </Field>
              <Field label="Port">
                <Input
                  className="font-mono"
                  type="number"
                  value={form.port}
                  onChange={(e) => patch({ port: Number(e.target.value) })}
                />
              </Field>
              <Field label="Username">
                <Input
                  value={form.username}
                  onChange={(e) => patch({ username: e.target.value })}
                  placeholder="admin"
                />
              </Field>
            </div>
          )}

          {form.type === 'sim' && (
            <Field label="Device type">
              <div className="grid grid-cols-2 gap-1">
                {(['linux', 'cisco'] as const).map((f) => (
                  <button
                    key={f}
                    type="button"
                    onClick={() => patch({ flavor: f })}
                    className={cn(
                      'rounded-sm border px-2 py-1 text-sm',
                      (form.flavor ?? 'linux') === f
                        ? 'border-primary bg-primary/15'
                        : 'border-border text-muted-foreground hover:bg-accent'
                    )}
                  >
                    {f === 'linux'
                      ? 'Linux server (shell + files)'
                      : 'Cisco IOS router/switch (CLI)'}
                  </button>
                ))}
              </div>
            </Field>
          )}

          {form.type === 'ssh' && (
            <div className="space-y-2">
              <Field label="Authentication">
                <div className="grid grid-cols-3 gap-1">
                  {(
                    [
                      ['password', 'Password'],
                      ['privateKey', 'Key file'],
                      ['agent', 'SSH agent']
                    ] as [AuthMethod, string][]
                  ).map(([id, label]) => (
                    <button
                      key={id}
                      type="button"
                      onClick={() => patch({ authMethod: id })}
                      className={cn(
                        'rounded-sm border px-2 py-1 text-sm',
                        form.authMethod === id
                          ? 'border-primary bg-primary/15'
                          : 'border-border text-muted-foreground hover:bg-accent'
                      )}
                    >
                      {label}
                    </button>
                  ))}
                </div>
              </Field>
              {form.authMethod === 'password' && (
                <Field label="Password (leave empty to type it in the terminal)">
                  <Input
                    type="password"
                    value={form.password ?? ''}
                    onChange={(e) => patch({ password: e.target.value })}
                  />
                </Field>
              )}
              {form.authMethod === 'privateKey' && (
                <div className="grid grid-cols-[1fr_1fr] gap-2">
                  <Field label="Private key">
                    <div className="flex gap-1">
                      <Input
                        className="font-mono"
                        value={form.privateKeyPath ?? ''}
                        onChange={(e) => patch({ privateKeyPath: e.target.value })}
                        placeholder="~/.ssh/id_ed25519"
                      />
                      <Button
                        type="button"
                        size="icon"
                        variant="outline"
                        title="Browse"
                        onClick={async () => {
                          const p = await window.api.dialog.pickPrivateKey()
                          if (p) patch({ privateKeyPath: p })
                        }}
                      >
                        <KeyRound className="h-3.5 w-3.5" />
                      </Button>
                    </div>
                  </Field>
                  <Field label="Passphrase">
                    <Input
                      type="password"
                      value={form.passphrase ?? ''}
                      onChange={(e) => patch({ passphrase: e.target.value })}
                    />
                  </Field>
                </div>
              )}
              {form.authMethod === 'agent' && (
                <p className="text-xs text-muted-foreground">
                  Uses the keys loaded in your running SSH agent (SSH_AUTH_SOCK).
                </p>
              )}
            </div>
          )}

          <Field label="Colour tag">
            <div className="flex items-center gap-1.5">
              <button
                type="button"
                title="None"
                onClick={() => patch({ color: undefined })}
                className={cn(
                  'h-4 w-4 rounded-sm border border-border',
                  !form.color && 'ring-1 ring-primary ring-offset-1 ring-offset-card'
                )}
              />
              {Object.entries(TAG_COLORS).map(([name, hex]) => (
                <button
                  key={name}
                  type="button"
                  title={name}
                  onClick={() => patch({ color: name })}
                  style={{ background: hex }}
                  className={cn(
                    'h-4 w-4 rounded-sm',
                    form.color === name && 'ring-1 ring-primary ring-offset-1 ring-offset-card'
                  )}
                />
              ))}
            </div>
          </Field>

          <div className="flex items-center justify-between pt-1">
            <span className="text-2xs text-muted-foreground">
              Credentials are stored encrypted on this device only.
            </span>
            <div className="flex gap-2">
              <Button type="button" size="sm" variant="outline" onClick={close}>
                Cancel
              </Button>
              <Button
                type="button"
                size="sm"
                variant="outline"
                disabled={!valid}
                onClick={() => submit(false)}
              >
                Save
              </Button>
              <Button type="submit" size="sm" disabled={!valid}>
                Save &amp; connect
              </Button>
            </div>
          </div>
        </form>
      </DialogContent>
    </Dialog>
  )
}

function Field({
  label,
  children
}: {
  label: string
  children: React.ReactNode
}): React.JSX.Element {
  return (
    <div className="space-y-1">
      <Label>{label}</Label>
      {children}
    </div>
  )
}
