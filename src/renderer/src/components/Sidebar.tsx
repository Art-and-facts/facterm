import { useEffect, useState } from 'react'
import { Plus, Server, Trash2 } from 'lucide-react'
import { Button } from '@renderer/components/ui/button'
import { Input } from '@renderer/components/ui/input'
import { Label } from '@renderer/components/ui/label'
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  DialogTrigger
} from '@renderer/components/ui/dialog'
import type { SshProfile } from '../../../shared/types'

interface SidebarProps {
  onSelectProfile: (profile: SshProfile) => void
}

const emptyProfile: Omit<SshProfile, 'id'> = {
  name: '',
  host: '',
  port: 22,
  username: '',
  authMethod: 'password',
  password: ''
}

export default function Sidebar({ onSelectProfile }: SidebarProps): React.JSX.Element {
  const [profiles, setProfiles] = useState<SshProfile[]>([])
  const [open, setOpen] = useState(false)
  const [form, setForm] = useState(emptyProfile)

  useEffect(() => {
    window.api.profiles.list().then(setProfiles)
  }, [])

  async function handleCreate(): Promise<void> {
    if (!form.name || !form.host || !form.username) return
    const profile: SshProfile = { ...form, id: crypto.randomUUID() }
    const updated = await window.api.profiles.save(profile)
    setProfiles(updated)
    setForm(emptyProfile)
    setOpen(false)
    onSelectProfile(profile)
  }

  async function handleDelete(id: string, e: React.MouseEvent): Promise<void> {
    e.stopPropagation()
    const updated = await window.api.profiles.remove(id)
    setProfiles(updated)
  }

  return (
    <aside className="flex h-full w-64 flex-col border-r border-border bg-sidebar">
      <div className="flex items-center justify-between px-3 py-3">
        <span className="font-mono text-[10px] font-medium uppercase tracking-[0.14em] text-muted-foreground">
          Connections
        </span>
        <Dialog open={open} onOpenChange={setOpen}>
          <DialogTrigger asChild>
            <Button size="icon" variant="ghost" aria-label="New connection profile">
              <Plus className="h-4 w-4" />
            </Button>
          </DialogTrigger>
          <DialogContent>
            <DialogTitle className="text-sm">New connection</DialogTitle>
            <DialogDescription className="mb-4 text-xs text-muted-foreground">
              Credentials are encrypted and stored on this device only.
            </DialogDescription>
            <div className="space-y-3">
              <div className="space-y-1">
                <Label htmlFor="name">Profile name</Label>
                <Input
                  id="name"
                  value={form.name}
                  onChange={(e) => setForm({ ...form, name: e.target.value })}
                  placeholder="core-router-1"
                />
              </div>
              <div className="grid grid-cols-3 gap-2">
                <div className="col-span-2 space-y-1">
                  <Label htmlFor="host">Host</Label>
                  <Input
                    id="host"
                    className="font-mono"
                    value={form.host}
                    onChange={(e) => setForm({ ...form, host: e.target.value })}
                    placeholder="10.0.0.1"
                  />
                </div>
                <div className="space-y-1">
                  <Label htmlFor="port">Port</Label>
                  <Input
                    id="port"
                    type="number"
                    className="font-mono"
                    value={form.port}
                    onChange={(e) => setForm({ ...form, port: Number(e.target.value) })}
                  />
                </div>
              </div>
              <div className="space-y-1">
                <Label htmlFor="username">Username</Label>
                <Input
                  id="username"
                  value={form.username}
                  onChange={(e) => setForm({ ...form, username: e.target.value })}
                  placeholder="admin"
                />
              </div>
              <div className="space-y-1">
                <Label htmlFor="password">Password</Label>
                <Input
                  id="password"
                  type="password"
                  value={form.password}
                  onChange={(e) => setForm({ ...form, password: e.target.value })}
                />
              </div>
              <Button className="w-full" onClick={handleCreate}>
                Save & Connect
              </Button>
            </div>
          </DialogContent>
        </Dialog>
      </div>

      <div className="flex-1 overflow-y-auto px-2">
        {profiles.length === 0 && (
          <p className="px-2 py-4 text-xs leading-relaxed text-muted-foreground">
            No connections saved yet. Add a device to reach it by SSH.
          </p>
        )}
        {profiles.map((profile) => (
          <button
            key={profile.id}
            onClick={() => onSelectProfile(profile)}
            className="group flex w-full items-center justify-between rounded-md px-2 py-2 text-left text-sm text-foreground transition-colors hover:bg-accent"
          >
            <span className="flex items-center gap-2 truncate">
              <Server className="h-3.5 w-3.5 shrink-0" />
              <span className="truncate">
                <span className="block truncate font-medium">{profile.name}</span>
                <span className="block truncate font-mono text-[11px] text-muted-foreground">
                  {profile.username}@{profile.host}
                </span>
              </span>
            </span>
            <Trash2
              className="h-3.5 w-3.5 shrink-0 opacity-0 hover:text-destructive group-hover:opacity-100"
              onClick={(e) => handleDelete(profile.id, e)}
            />
          </button>
        ))}
      </div>
    </aside>
  )
}
