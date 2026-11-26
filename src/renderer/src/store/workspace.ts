import { create } from 'zustand'
import type { SessionProfile, SessionStatus, TransferEvent } from '../../../shared/types'
import {
  computeLayout,
  leaves,
  neighbour,
  removeLeaf,
  setRatio,
  splitLeaf,
  type Dir,
  type LayoutNode
} from '@renderer/lib/layout'

export type PaneStatus = 'idle' | SessionStatus
export type Theme = 'system' | 'light' | 'dark'

export interface Pane {
  id: string
  profile: SessionProfile
  /** Id of the live main-process session; changes on every (re)connect. */
  sessionId: string | null
  status: PaneStatus
  error?: string
  /** Bumped to make the pane open a fresh session. */
  attempt: number
  /** False for restored SSH panes: they wait for an explicit reconnect. */
  started: boolean
}

export interface Tab {
  id: string
  root: LayoutNode
  active: string
  explorer: boolean
  /** Pane currently maximised within the tab, if any. */
  zoom: string | null
}

export interface UiState {
  sidebar: boolean
  sidebarW: number
  explorerW: number
  ai: boolean
  fontSize: number
  highlight: boolean
  theme: Theme
  palette: boolean
  find: boolean
  /** null = closed. `profile` set = editing that session; otherwise creating from `draft`. */
  sessionDialog: { profile: SessionProfile | null; draft?: Partial<SessionProfile> } | null
}

const uid = (): string => crypto.randomUUID()

export function localProfile(): SessionProfile {
  return {
    id: 'local',
    name: 'Local shell',
    type: 'local',
    folder: '',
    host: 'localhost',
    port: 0,
    username: '',
    authMethod: 'password'
  }
}

/** Parses `[user@]host[:port]` from the quick-connect box into a throwaway SSH profile. */
export function parseQuickConnect(text: string): SessionProfile | null {
  const m = /^(?:([^@\s]+)@)?([^:\s@]+)(?::(\d{1,5}))?$/.exec(text.trim())
  if (!m) return null
  return {
    id: 'quick-' + uid(),
    name: m[2],
    type: 'ssh',
    folder: '',
    host: m[2],
    port: m[3] ? Number(m[3]) : 22,
    username: m[1] ?? '',
    authMethod: 'password'
  }
}

const hasExplorer = (p: SessionProfile): boolean =>
  p.type === 'ssh' || (p.type === 'sim' && p.flavor !== 'cisco')

export const folderAncestors = (path: string): string[] => {
  const parts = path.split('/').filter(Boolean)
  return parts.map((_, i) => parts.slice(0, i + 1).join('/'))
}

interface WorkspaceState {
  loaded: boolean
  profiles: SessionProfile[]
  folders: string[]
  tabs: Tab[]
  panes: Record<string, Pane>
  activeTab: string | null
  ui: UiState
  transfers: Record<string, TransferEvent>

  init: () => Promise<void>

  // library
  saveProfile: (profile: SessionProfile) => void
  deleteProfiles: (ids: string[]) => void
  moveProfile: (id: string, folder: string) => void
  createFolder: (path: string) => void
  renameFolder: (from: string, to: string) => void
  deleteFolder: (path: string) => void

  // tabs and panes
  openProfile: (profile: SessionProfile, opts?: { split?: Dir; index?: number }) => void
  duplicateActive: () => void
  closePane: (paneId: string) => void
  closeTab: (tabId: string) => void
  selectTab: (tabId: string) => void
  cycleTab: (delta: number) => void
  moveTab: (from: number, to: number) => void
  focusPane: (paneId: string) => void
  focusDirection: (d: 'left' | 'right' | 'up' | 'down') => void
  splitActive: (dir: Dir, profile?: SessionProfile) => void
  splitPane: (paneId: string, dir: Dir, freshFirst: boolean, profile: SessionProfile) => void
  setSplitRatio: (tabId: string, splitId: string, ratio: number) => void
  toggleExplorer: () => void
  toggleZoom: () => void
  reconnect: (paneId: string) => void

  // runtime
  setPaneSession: (paneId: string, sessionId: string | null) => void
  setPaneStatus: (paneId: string, status: PaneStatus, error?: string) => void
  setUi: (patch: Partial<UiState>) => void
  setTransfer: (e: TransferEvent) => void
  clearTransfers: (sessionId: string) => void
}

export const useWorkspace = create<WorkspaceState>((set, get) => {
  const persistLibrary = (): void => {
    const { profiles, folders } = get()
    void window.api.library.set({ profiles, folders })
  }

  const newTab = (pane: Pane, index?: number): Tab => {
    const tab: Tab = {
      id: uid(),
      root: { t: 'leaf', pane: pane.id },
      active: pane.id,
      explorer: hasExplorer(pane.profile),
      zoom: null
    }
    set((s) => {
      const tabs = [...s.tabs]
      tabs.splice(index ?? tabs.length, 0, tab)
      return { tabs, activeTab: tab.id, panes: { ...s.panes, [pane.id]: pane } }
    })
    return tab
  }

  const makePane = (profile: SessionProfile): Pane => ({
    id: uid(),
    profile,
    sessionId: null,
    status: 'connecting',
    attempt: 0,
    started: true
  })

  const tabOfPane = (paneId: string): Tab | undefined =>
    get().tabs.find((t) => leaves(t.root).includes(paneId))

  return {
    loaded: false,
    profiles: [],
    folders: [],
    tabs: [],
    panes: {},
    activeTab: null,
    ui: loadUi(),
    transfers: {},

    init: async () => {
      const library = await window.api.library.get()
      set({ profiles: library.profiles, folders: library.folders })
      restoreWorkspace(set, library.profiles)
      set({ loaded: true })
    },

    // ---- library -----------------------------------------------------------
    saveProfile: (profile) => {
      set((s) => {
        const exists = s.profiles.some((p) => p.id === profile.id)
        const profiles = exists
          ? s.profiles.map((p) => (p.id === profile.id ? profile : p))
          : [...s.profiles, profile]
        const folders = Array.from(new Set([...s.folders, ...folderAncestors(profile.folder)]))
        return { profiles, folders }
      })
      persistLibrary()
    },
    deleteProfiles: (ids) => {
      set((s) => ({ profiles: s.profiles.filter((p) => !ids.includes(p.id)) }))
      persistLibrary()
    },
    moveProfile: (id, folder) => {
      set((s) => ({
        profiles: s.profiles.map((p) => (p.id === id ? { ...p, folder } : p)),
        folders: Array.from(new Set([...s.folders, ...folderAncestors(folder)]))
      }))
      persistLibrary()
    },
    createFolder: (path) => {
      set((s) => ({ folders: Array.from(new Set([...s.folders, ...folderAncestors(path)])) }))
      persistLibrary()
    },
    renameFolder: (from, to) => {
      const remap = (f: string): string =>
        f === from ? to : f.startsWith(from + '/') ? to + f.slice(from.length) : f
      set((s) => ({
        profiles: s.profiles.map((p) => ({ ...p, folder: remap(p.folder) })),
        folders: Array.from(new Set(s.folders.map(remap).flatMap(folderAncestors)))
      }))
      persistLibrary()
    },
    deleteFolder: (path) => {
      const parent = path.split('/').slice(0, -1).join('/')
      const inside = (f: string): boolean => f === path || f.startsWith(path + '/')
      set((s) => ({
        // Sessions are never deleted with their folder: they move up one level.
        profiles: s.profiles.map((p) => (inside(p.folder) ? { ...p, folder: parent } : p)),
        folders: s.folders.filter((f) => !inside(f))
      }))
      persistLibrary()
    },

    // ---- tabs and panes ----------------------------------------------------
    openProfile: (profile, opts) => {
      if (opts?.split) return get().splitActive(opts.split, profile)
      newTab(makePane(profile), opts?.index)
    },
    duplicateActive: () => {
      const pane = activePaneOf(get())
      if (pane) newTab(makePane(pane.profile))
    },
    closePane: (paneId) => {
      const tab = tabOfPane(paneId)
      if (!tab) return
      const root = removeLeaf(tab.root, paneId)
      set((s) => {
        const panes = { ...s.panes }
        delete panes[paneId]
        if (!root) {
          const idx = s.tabs.findIndex((t) => t.id === tab.id)
          const tabs = s.tabs.filter((t) => t.id !== tab.id)
          const activeTab =
            s.activeTab === tab.id
              ? ((tabs[idx] ?? tabs[idx - 1] ?? null)?.id ?? null)
              : s.activeTab
          return { tabs, panes, activeTab }
        }
        const remaining = leaves(root)
        return {
          panes,
          tabs: s.tabs.map((t) =>
            t.id === tab.id
              ? {
                  ...t,
                  root,
                  active: t.active === paneId ? remaining[0] : t.active,
                  zoom: t.zoom === paneId ? null : t.zoom
                }
              : t
          )
        }
      })
    },
    closeTab: (tabId) => {
      const tab = get().tabs.find((t) => t.id === tabId)
      if (!tab) return
      const ids = leaves(tab.root)
      set((s) => {
        const idx = s.tabs.findIndex((t) => t.id === tabId)
        const tabs = s.tabs.filter((t) => t.id !== tabId)
        const panes = { ...s.panes }
        ids.forEach((id) => delete panes[id])
        const activeTab =
          s.activeTab === tabId ? ((tabs[idx] ?? tabs[idx - 1] ?? null)?.id ?? null) : s.activeTab
        return { tabs, panes, activeTab }
      })
    },
    selectTab: (tabId) => set({ activeTab: tabId }),
    cycleTab: (delta) => {
      const { tabs, activeTab } = get()
      if (!tabs.length) return
      const i = tabs.findIndex((t) => t.id === activeTab)
      set({ activeTab: tabs[(i + delta + tabs.length) % tabs.length].id })
    },
    moveTab: (from, to) =>
      set((s) => {
        if (from === to || from < 0 || to < 0 || from >= s.tabs.length || to >= s.tabs.length)
          return s
        const tabs = [...s.tabs]
        const [moved] = tabs.splice(from, 1)
        tabs.splice(to, 0, moved)
        return { tabs }
      }),
    focusPane: (paneId) => {
      const tab = tabOfPane(paneId)
      if (!tab) return
      set((s) => ({
        activeTab: tab.id,
        tabs: s.tabs.map((t) => (t.id === tab.id ? { ...t, active: paneId } : t))
      }))
    },
    focusDirection: (d) => {
      const tab = activeTabOf(get())
      if (!tab) return
      const { rects } = computeLayout(tab.root)
      const next = neighbour(rects, tab.active, d)
      if (next) get().focusPane(next)
    },
    splitActive: (dir, profile) => {
      const tab = activeTabOf(get())
      if (!tab) return
      const source = get().panes[tab.active]
      get().splitPane(tab.active, dir, false, profile ?? source?.profile ?? localProfile())
    },
    splitPane: (paneId, dir, freshFirst, profile) => {
      const tab = tabOfPane(paneId)
      if (!tab) return
      const pane = makePane(profile)
      set((s) => ({
        panes: { ...s.panes, [pane.id]: pane },
        activeTab: tab.id,
        tabs: s.tabs.map((t) =>
          t.id === tab.id
            ? {
                ...t,
                root: splitLeaf(t.root, paneId, pane.id, dir, freshFirst, uid()),
                active: pane.id,
                zoom: null
              }
            : t
        )
      }))
    },
    setSplitRatio: (tabId, splitId, ratio) =>
      set((s) => ({
        tabs: s.tabs.map((t) =>
          t.id === tabId ? { ...t, root: setRatio(t.root, splitId, ratio) } : t
        )
      })),
    toggleExplorer: () => {
      const tab = activeTabOf(get())
      if (tab)
        set((s) => ({
          tabs: s.tabs.map((t) => (t.id === tab.id ? { ...t, explorer: !t.explorer } : t))
        }))
    },
    toggleZoom: () => {
      const tab = activeTabOf(get())
      if (!tab || leaves(tab.root).length < 2) return
      set((s) => ({
        tabs: s.tabs.map((t) => (t.id === tab.id ? { ...t, zoom: t.zoom ? null : t.active } : t))
      }))
    },
    reconnect: (paneId) =>
      set((s) => {
        const pane = s.panes[paneId]
        if (!pane) return s
        return {
          panes: {
            ...s.panes,
            [paneId]: {
              ...pane,
              attempt: pane.attempt + 1,
              started: true,
              status: 'connecting',
              error: undefined
            }
          }
        }
      }),

    // ---- runtime -----------------------------------------------------------
    setPaneSession: (paneId, sessionId) =>
      set((s) =>
        s.panes[paneId] ? { panes: { ...s.panes, [paneId]: { ...s.panes[paneId], sessionId } } } : s
      ),
    setPaneStatus: (paneId, status, error) =>
      set((s) =>
        s.panes[paneId]
          ? { panes: { ...s.panes, [paneId]: { ...s.panes[paneId], status, error } } }
          : s
      ),
    setUi: (patch) => set((s) => ({ ui: { ...s.ui, ...patch } })),
    setTransfer: (e) => set((s) => ({ transfers: { ...s.transfers, [e.id]: e } })),
    clearTransfers: (sessionId) =>
      set((s) => ({
        transfers: Object.fromEntries(
          Object.entries(s.transfers).filter(
            ([, t]) => t.sessionId !== sessionId || t.state === 'active'
          )
        )
      }))
  }
})

export const activeTabOf = (s: Pick<WorkspaceState, 'tabs' | 'activeTab'>): Tab | undefined =>
  s.tabs.find((t) => t.id === s.activeTab)

export const activePaneOf = (
  s: Pick<WorkspaceState, 'tabs' | 'activeTab' | 'panes'>
): Pane | undefined => {
  const tab = activeTabOf(s)
  return tab ? s.panes[tab.active] : undefined
}

export function useActiveTab(): Tab | undefined {
  return useWorkspace((s) => activeTabOf(s))
}

export function useActivePane(): Pane | undefined {
  return useWorkspace((s) => activePaneOf(s))
}

// ---- persistence -------------------------------------------------------------

const UI_KEY = 'facterm.ui.v1'
const WS_KEY = 'facterm.workspace.v1'

function loadUi(): UiState {
  const defaults: UiState = {
    sidebar: true,
    sidebarW: 248,
    explorerW: 340,
    ai: false,
    fontSize: 13,
    highlight: true,
    theme: 'system',
    palette: false,
    find: false,
    sessionDialog: null
  }
  try {
    const saved = JSON.parse(localStorage.getItem(UI_KEY) ?? '{}')
    return { ...defaults, ...saved, palette: false, find: false, sessionDialog: null }
  } catch {
    return defaults
  }
}

export function applyTheme(theme: Theme): void {
  const root = document.documentElement
  if (theme === 'system') root.removeAttribute('data-theme')
  else root.setAttribute('data-theme', theme)
}

type Setter = (partial: Partial<WorkspaceState>) => void

function restoreWorkspace(set: Setter, profiles: SessionProfile[]): void {
  try {
    const raw = JSON.parse(localStorage.getItem(WS_KEY) ?? 'null') as {
      tabs: Tab[]
      panes: Record<string, Pane>
      activeTab: string | null
    } | null
    if (!raw) return
    const panes: Record<string, Pane> = {}
    for (const [id, p] of Object.entries(raw.panes)) {
      // Prefer the saved library entry: it has credentials and the latest edits.
      const profile = profiles.find((x) => x.id === p.profile.id) ?? p.profile
      const started = profile.type !== 'ssh'
      panes[id] = {
        id,
        profile,
        sessionId: null,
        status: started ? 'connecting' : 'idle',
        attempt: 0,
        started
      }
    }
    const tabs = raw.tabs.filter((t) => leaves(t.root).every((id) => panes[id]))
    const activeTab = tabs.some((t) => t.id === raw.activeTab)
      ? raw.activeTab
      : (tabs[0]?.id ?? null)
    set({ tabs, panes, activeTab })
  } catch {
    // A corrupt snapshot just means starting with an empty workspace.
  }
}

/** Secrets only ever live in the encrypted main-process store, never in localStorage. */
function stripSecrets(p: SessionProfile): SessionProfile {
  return { ...p, password: undefined, passphrase: undefined }
}

let saveTimer: ReturnType<typeof setTimeout> | undefined
useWorkspace.subscribe((s, prev) => {
  if (!s.loaded) return
  if (s.ui !== prev.ui) {
    const { palette: _p, find: _f, sessionDialog: _d, ...persisted } = s.ui
    localStorage.setItem(UI_KEY, JSON.stringify(persisted))
    if (s.ui.theme !== prev.ui.theme) applyTheme(s.ui.theme)
  }
  if (s.tabs === prev.tabs && s.panes === prev.panes && s.activeTab === prev.activeTab) return
  clearTimeout(saveTimer)
  saveTimer = setTimeout(() => {
    const { tabs, panes, activeTab } = useWorkspace.getState()
    const slim = Object.fromEntries(
      Object.entries(panes).map(([id, p]) => [id, { id, profile: stripSecrets(p.profile) }])
    )
    localStorage.setItem(WS_KEY, JSON.stringify({ tabs, panes: slim, activeTab }))
  }, 300)
})
