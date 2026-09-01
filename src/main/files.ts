import { dialog, type BrowserWindow } from 'electron'
import { writeFile } from 'fs/promises'

export async function saveText(
  window: BrowserWindow,
  defaultFileName: string,
  content: string
): Promise<boolean> {
  const result = await dialog.showSaveDialog(window, {
    defaultPath: defaultFileName,
    filters: [
      { name: 'Text / Config', extensions: ['txt', 'cfg', 'conf', 'log'] },
      { name: 'JSON', extensions: ['json'] },
      { name: 'All Files', extensions: ['*'] }
    ]
  })
  if (result.canceled || !result.filePath) return false
  await writeFile(result.filePath, content, 'utf8')
  return true
}
