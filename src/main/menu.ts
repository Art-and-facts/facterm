import { Menu, type BrowserWindow, type MenuItemConstructorOptions } from 'electron'
import { COMMANDS, type CommandDef } from '../shared/commands'

const isMac = process.platform === 'darwin'

/**
 * Native menu. Every app command lives here so its accelerator is handled by
 * the OS (on macOS the menu sees Cmd+key before the page does). Items just
 * forward the command id to the renderer, which owns all the state.
 */
export function buildMenu(win: () => BrowserWindow | null, isDev: boolean): void {
  const send = (id: string): void => win()?.webContents.send('menu:command', id)
  const item = (cmd: CommandDef): MenuItemConstructorOptions => ({
    label: cmd.label,
    accelerator: isMac ? cmd.mac : cmd.other,
    click: () => send(cmd.id)
  })
  const group = (
    name: CommandDef['group'],
    label = name as string
  ): MenuItemConstructorOptions => ({
    label,
    submenu: COMMANDS.filter((c) => c.group === name).map(item)
  })

  const template: MenuItemConstructorOptions[] = [
    ...(isMac ? [{ role: 'appMenu' } as MenuItemConstructorOptions] : []),
    group('Session'),
    // Windows/Linux edit shortcuts are handled by the page itself; the menu
    // is only needed on macOS, where text fields rely on it for Cmd+C/V/X/A.
    ...(isMac
      ? ([
          {
            label: 'Edit',
            submenu: [
              { role: 'undo' },
              { role: 'redo' },
              { type: 'separator' },
              { role: 'cut' },
              { role: 'copy' },
              { role: 'paste' },
              { label: 'Select All', accelerator: 'Cmd+A', click: () => send('edit.selectAll') }
            ]
          }
        ] as MenuItemConstructorOptions[])
      : []),
    group('Tab'),
    group('Pane'),
    group('Terminal'),
    group('View'),
    { role: 'windowMenu' },
    ...(isDev
      ? ([
          { label: 'Dev', submenu: [{ role: 'reload' }, { role: 'toggleDevTools' }] }
        ] as MenuItemConstructorOptions[])
      : [])
  ]
  Menu.setApplicationMenu(Menu.buildFromTemplate(template))
}
