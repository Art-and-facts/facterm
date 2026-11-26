/**
 * Every app-level command, with its shortcut per platform. The main process
 * builds the native menu (and its accelerators) from this table; the
 * renderer shows the same shortcuts in the command palette. Menu items send
 * the command id to the renderer, which owns all the state.
 *
 * Non-mac shortcuts avoid bare Ctrl+letter chords: those belong to the
 * shell (Ctrl+W deletes a word, Ctrl+D is EOF, Ctrl+R is reverse search).
 */
export interface CommandDef {
  id: string
  label: string
  group: 'Session' | 'Tab' | 'Pane' | 'View' | 'Terminal'
  mac?: string
  other?: string
}

export const COMMANDS: CommandDef[] = [
  {
    id: 'session.new',
    label: 'New session…',
    group: 'Session',
    mac: 'Cmd+N',
    other: 'Ctrl+Shift+N'
  },
  {
    id: 'session.local',
    label: 'New local terminal',
    group: 'Session',
    mac: 'Cmd+T',
    other: 'Ctrl+Shift+T'
  },
  {
    id: 'session.quick',
    label: 'Quick connect…',
    group: 'Session',
    mac: 'Cmd+L',
    other: 'Ctrl+Shift+L'
  },
  {
    id: 'session.reconnect',
    label: 'Reconnect session',
    group: 'Session',
    mac: 'Cmd+Shift+R',
    other: 'Ctrl+Shift+R'
  },
  { id: 'session.duplicate', label: 'Duplicate session in new tab', group: 'Session' },
  {
    id: 'palette.open',
    label: 'Go to session / command…',
    group: 'Session',
    mac: 'Cmd+P',
    other: 'Ctrl+Shift+P'
  },

  { id: 'tab.close', label: 'Close tab', group: 'Tab', mac: 'Cmd+Shift+W', other: 'Ctrl+Shift+Q' },
  { id: 'tab.next', label: 'Next tab', group: 'Tab', mac: 'Ctrl+Tab', other: 'Ctrl+Tab' },
  {
    id: 'tab.prev',
    label: 'Previous tab',
    group: 'Tab',
    mac: 'Ctrl+Shift+Tab',
    other: 'Ctrl+Shift+Tab'
  },
  {
    id: 'tab.moveLeft',
    label: 'Move tab left',
    group: 'Tab',
    mac: 'Cmd+Shift+[',
    other: 'Ctrl+Shift+PageUp'
  },
  {
    id: 'tab.moveRight',
    label: 'Move tab right',
    group: 'Tab',
    mac: 'Cmd+Shift+]',
    other: 'Ctrl+Shift+PageDown'
  },

  {
    id: 'pane.splitRight',
    label: 'Split right',
    group: 'Pane',
    mac: 'Cmd+D',
    other: 'Ctrl+Shift+D'
  },
  {
    id: 'pane.splitDown',
    label: 'Split down',
    group: 'Pane',
    mac: 'Cmd+Shift+D',
    other: 'Ctrl+Shift+E'
  },
  { id: 'pane.close', label: 'Close pane', group: 'Pane', mac: 'Cmd+W', other: 'Ctrl+Shift+W' },
  {
    id: 'pane.focusLeft',
    label: 'Focus pane left',
    group: 'Pane',
    mac: 'Cmd+Alt+Left',
    other: 'Ctrl+Alt+Left'
  },
  {
    id: 'pane.focusRight',
    label: 'Focus pane right',
    group: 'Pane',
    mac: 'Cmd+Alt+Right',
    other: 'Ctrl+Alt+Right'
  },
  {
    id: 'pane.focusUp',
    label: 'Focus pane up',
    group: 'Pane',
    mac: 'Cmd+Alt+Up',
    other: 'Ctrl+Alt+Up'
  },
  {
    id: 'pane.focusDown',
    label: 'Focus pane down',
    group: 'Pane',
    mac: 'Cmd+Alt+Down',
    other: 'Ctrl+Alt+Down'
  },
  {
    id: 'pane.zoom',
    label: 'Maximize / restore pane',
    group: 'Pane',
    mac: 'Cmd+Shift+Enter',
    other: 'Ctrl+Shift+Enter'
  },

  {
    id: 'view.sidebar',
    label: 'Toggle sessions sidebar',
    group: 'View',
    mac: 'Cmd+B',
    other: 'Ctrl+B'
  },
  {
    id: 'view.explorer',
    label: 'Toggle file explorer',
    group: 'View',
    mac: 'Cmd+E',
    other: 'Ctrl+Shift+B'
  },
  { id: 'view.ai', label: 'Toggle AI panel', group: 'View', mac: 'Cmd+I', other: 'Ctrl+Shift+I' },
  { id: 'view.theme', label: 'Toggle light / dark theme', group: 'View' },

  {
    id: 'term.find',
    label: 'Find in terminal',
    group: 'Terminal',
    mac: 'Cmd+F',
    other: 'Ctrl+Shift+F'
  },
  {
    id: 'term.clear',
    label: 'Clear terminal',
    group: 'Terminal',
    mac: 'Cmd+K',
    other: 'Ctrl+Shift+K'
  },
  {
    id: 'term.fontUp',
    label: 'Increase font size',
    group: 'Terminal',
    mac: 'Cmd+=',
    other: 'Ctrl+='
  },
  {
    id: 'term.fontDown',
    label: 'Decrease font size',
    group: 'Terminal',
    mac: 'Cmd+-',
    other: 'Ctrl+-'
  },
  {
    id: 'term.fontReset',
    label: 'Reset font size',
    group: 'Terminal',
    mac: 'Cmd+0',
    other: 'Ctrl+0'
  },
  { id: 'term.export', label: 'Export terminal output…', group: 'Terminal' },
  { id: 'term.scan', label: 'Quick scan device output', group: 'Terminal' },
  { id: 'term.analyze', label: 'Analyze device with AI', group: 'Terminal' }
]
