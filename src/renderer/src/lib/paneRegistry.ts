/** Imperative handles to live terminals, keyed by pane id (xterm instances aren't React state). */
export interface PaneHandle {
  getBuffer: () => string
  focus: () => void
  clear: () => void
  /** Types text at the prompt without pressing Enter. */
  write: (data: string) => void
  findNext: (term: string, incremental?: boolean) => void
  findPrevious: (term: string) => void
  clearFind: () => void
  selectAll: () => void
  cols: () => number
  rows: () => number
}

const handles = new Map<string, PaneHandle>()

export const registerPane = (id: string, h: PaneHandle): (() => void) => {
  handles.set(id, h)
  return () => {
    if (handles.get(id) === h) handles.delete(id)
  }
}
export const paneHandle = (id: string | undefined | null): PaneHandle | undefined =>
  id ? handles.get(id) : undefined
