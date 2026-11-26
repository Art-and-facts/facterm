/// <reference types="vite/client" />

import type { FactermApi } from '../../preload/index'

declare global {
  interface Window {
    api: FactermApi
  }
}
