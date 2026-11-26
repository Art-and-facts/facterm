/**
 * Pure helpers for the split-pane layout tree. A tab's layout is a binary
 * tree: leaves are panes, splits divide their rectangle by `ratio`.
 *
 * Panes are rendered flat and absolutely positioned from `computeRects`,
 * never nested, so splitting or closing a neighbour never remounts a
 * terminal (which would kill its session).
 */
export type Dir = 'row' | 'col'

export type LayoutNode =
  | { t: 'leaf'; pane: string }
  | { t: 'split'; id: string; dir: Dir; ratio: number; a: LayoutNode; b: LayoutNode }

export interface Rect {
  x: number
  y: number
  w: number
  h: number
}

export interface Divider {
  id: string
  dir: Dir
  /** Rectangle of the whole split region this divider belongs to (0..1). */
  region: Rect
  ratio: number
}

export const MIN_RATIO = 0.08

export function leaves(node: LayoutNode): string[] {
  return node.t === 'leaf' ? [node.pane] : [...leaves(node.a), ...leaves(node.b)]
}

export function computeLayout(
  node: LayoutNode,
  rect: Rect = { x: 0, y: 0, w: 1, h: 1 },
  rects: Record<string, Rect> = {},
  dividers: Divider[] = []
): { rects: Record<string, Rect>; dividers: Divider[] } {
  if (node.t === 'leaf') {
    rects[node.pane] = rect
    return { rects, dividers }
  }
  const { dir, ratio } = node
  const a: Rect = dir === 'row' ? { ...rect, w: rect.w * ratio } : { ...rect, h: rect.h * ratio }
  const b: Rect =
    dir === 'row'
      ? { x: rect.x + a.w, y: rect.y, w: rect.w - a.w, h: rect.h }
      : { x: rect.x, y: rect.y + a.h, w: rect.w, h: rect.h - a.h }
  dividers.push({ id: node.id, dir, region: rect, ratio })
  computeLayout(node.a, a, rects, dividers)
  computeLayout(node.b, b, rects, dividers)
  return { rects, dividers }
}

/** Replaces `target` with a split holding `target` and `fresh`. */
export function splitLeaf(
  node: LayoutNode,
  target: string,
  fresh: string,
  dir: Dir,
  freshFirst: boolean,
  splitId: string
): LayoutNode {
  if (node.t === 'leaf') {
    if (node.pane !== target) return node
    const old: LayoutNode = node
    const added: LayoutNode = { t: 'leaf', pane: fresh }
    return {
      t: 'split',
      id: splitId,
      dir,
      ratio: 0.5,
      a: freshFirst ? added : old,
      b: freshFirst ? old : added
    }
  }
  return {
    ...node,
    a: splitLeaf(node.a, target, fresh, dir, freshFirst, splitId),
    b: splitLeaf(node.b, target, fresh, dir, freshFirst, splitId)
  }
}

/** Removes a leaf; its sibling takes the freed space. Returns null if it was the last pane. */
export function removeLeaf(node: LayoutNode, target: string): LayoutNode | null {
  if (node.t === 'leaf') return node.pane === target ? null : node
  const a = removeLeaf(node.a, target)
  const b = removeLeaf(node.b, target)
  if (!a) return b
  if (!b) return a
  return { ...node, a, b }
}

export function setRatio(node: LayoutNode, splitId: string, ratio: number): LayoutNode {
  if (node.t === 'leaf') return node
  const clamped = Math.min(1 - MIN_RATIO, Math.max(MIN_RATIO, ratio))
  if (node.id === splitId) return { ...node, ratio: clamped }
  return { ...node, a: setRatio(node.a, splitId, ratio), b: setRatio(node.b, splitId, ratio) }
}

/** The pane adjacent to `from` in a direction, chosen by geometry (closest, then most overlapping). */
export function neighbour(
  rects: Record<string, Rect>,
  from: string,
  direction: 'left' | 'right' | 'up' | 'down'
): string | null {
  const r = rects[from]
  if (!r) return null
  const eps = 1e-6
  let best: { id: string; gap: number; overlap: number } | null = null
  for (const [id, o] of Object.entries(rects)) {
    if (id === from) continue
    let gap: number
    let overlap: number
    if (direction === 'left' || direction === 'right') {
      gap = direction === 'left' ? r.x - (o.x + o.w) : o.x - (r.x + r.w)
      overlap = Math.min(r.y + r.h, o.y + o.h) - Math.max(r.y, o.y)
    } else {
      gap = direction === 'up' ? r.y - (o.y + o.h) : o.y - (r.y + r.h)
      overlap = Math.min(r.x + r.w, o.x + o.w) - Math.max(r.x, o.x)
    }
    if (gap < -eps || overlap <= eps) continue
    if (
      !best ||
      gap < best.gap - eps ||
      (Math.abs(gap - best.gap) <= eps && overlap > best.overlap)
    )
      best = { id, gap, overlap }
  }
  return best?.id ?? null
}
