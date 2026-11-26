import Store from 'electron-store'
import { randomBytes } from 'crypto'
import type { AiSettings, SessionProfile } from '../shared/types'

interface StoreSchema {
  profiles: Partial<SessionProfile>[]
  folders: string[]
  seeded: boolean
  knownHosts: Record<string, string>
  aiSettings: AiSettings | null
  encryptionSeed: string
}

// The store file name and key keep their pre-rename "netpet" values on
// purpose: changing either would make existing saved sessions and AI keys
// unreadable after the app was renamed to facterm.
//
// electron-store's `encryptionKey` lightly obfuscates values on disk so a
// profile or API key is never sitting in the config file as plain JSON.
// The key itself is machine-local and never leaves the device.
const store = new Store<StoreSchema>({
  name: 'netpet-config',
  encryptionKey: 'netpet-local-v1',
  defaults: {
    profiles: [],
    folders: [],
    seeded: false,
    knownHosts: {},
    aiSettings: null,
    encryptionSeed: randomBytes(16).toString('hex')
  }
})

const SIM_FOLDER = 'Simulated Lab'

function simProfile(name: string, host: string, flavor: 'linux' | 'cisco'): SessionProfile {
  return {
    id: randomBytes(8).toString('hex'),
    name,
    type: 'sim',
    folder: SIM_FOLDER,
    host,
    port: 22,
    username: flavor === 'linux' ? 'admin' : 'netops',
    authMethod: 'password',
    flavor,
    color: 'amber'
  }
}

/** Fill in fields introduced after v0.1 (profiles used to be SSH-only). */
function normalize(p: Partial<SessionProfile>): SessionProfile {
  return {
    id: p.id ?? randomBytes(8).toString('hex'),
    name: p.name ?? p.host ?? 'session',
    type: p.type ?? 'ssh',
    folder: p.folder ?? '',
    host: p.host ?? '',
    port: p.port ?? 22,
    username: p.username ?? '',
    authMethod: p.authMethod ?? 'password',
    password: p.password,
    privateKeyPath: p.privateKeyPath,
    passphrase: p.passphrase,
    flavor: p.flavor,
    color: p.color
  }
}

export interface Library {
  profiles: SessionProfile[]
  folders: string[]
}

export function getLibrary(): Library {
  // First run: seed a few clearly-labelled simulated devices so the app is
  // explorable without a server. They are ordinary, deletable sessions.
  if (!store.get('seeded')) {
    const existing = store.get('profiles', [])
    store.set('profiles', [
      ...existing,
      simProfile('web-01', '10.20.0.11', 'linux'),
      simProfile('db-01', '10.20.0.21', 'linux'),
      simProfile('core-sw-01', '10.20.0.2', 'cisco'),
      simProfile('edge-rtr-01', '10.20.0.1', 'cisco')
    ])
    store.set('folders', [...store.get('folders', []), SIM_FOLDER])
    store.set('seeded', true)
  }
  return { profiles: store.get('profiles', []).map(normalize), folders: store.get('folders', []) }
}

export function setLibrary(library: Library): void {
  store.set('profiles', library.profiles)
  store.set('folders', library.folders)
}

export function getKnownHost(key: string): string | undefined {
  return store.get('knownHosts', {})[key]
}

export function setKnownHost(key: string, fingerprint: string): void {
  store.set('knownHosts', { ...store.get('knownHosts', {}), [key]: fingerprint })
}

export function getAiSettings(): AiSettings | null {
  return store.get('aiSettings', null)
}

export function saveAiSettings(settings: AiSettings): void {
  store.set('aiSettings', settings)
}
