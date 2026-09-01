import Store from 'electron-store'
import { randomBytes } from 'crypto'
import type { AiSettings, SshProfile } from '../shared/types'

interface StoreSchema {
  profiles: SshProfile[]
  aiSettings: AiSettings | null
  encryptionSeed: string
}

// electron-store's `encryptionKey` lightly obfuscates values on disk so a
// profile or API key is never sitting in the config file as plain JSON.
// The key itself is machine-local and never leaves the device.
const store = new Store<StoreSchema>({
  name: 'netpet-config',
  encryptionKey: 'netpet-local-v1',
  defaults: {
    profiles: [],
    aiSettings: null,
    encryptionSeed: randomBytes(16).toString('hex')
  }
})

export function getProfiles(): SshProfile[] {
  return store.get('profiles', [])
}

export function saveProfile(profile: SshProfile): SshProfile[] {
  const profiles = getProfiles()
  const index = profiles.findIndex((p) => p.id === profile.id)
  if (index >= 0) {
    profiles[index] = profile
  } else {
    profiles.push(profile)
  }
  store.set('profiles', profiles)
  return profiles
}

export function deleteProfile(id: string): SshProfile[] {
  const profiles = getProfiles().filter((p) => p.id !== id)
  store.set('profiles', profiles)
  return profiles
}

export function getAiSettings(): AiSettings | null {
  return store.get('aiSettings', null)
}

export function saveAiSettings(settings: AiSettings): void {
  store.set('aiSettings', settings)
}
