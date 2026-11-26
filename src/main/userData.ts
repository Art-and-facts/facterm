import { app } from 'electron'
import { join } from 'path'

// Imported first in index.ts, before electron-store is constructed: the store
// resolves its folder from userData at construction time, so setting the path
// anywhere later would silently have no effect.
//
// The app used to be called "netpet". Electron derives the user-data folder
// from the app name, so pin it to the old location to keep saved sessions.
// FACTERM_USER_DATA overrides it (used for isolated test runs).
app.setPath('userData', process.env.FACTERM_USER_DATA ?? join(app.getPath('appData'), 'netpet'))
