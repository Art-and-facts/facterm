/// <reference types="vite/client" />

import type { NetPetApi } from '../../preload/index'

declare global {
  interface Window {
    api: NetPetApi
  }
}
