import { useMemo, useState } from 'react'
import { AlertTriangle, Download, Loader2, Network, Radar, Zap } from 'lucide-react'
import { Dialog, DialogContent, DialogTitle } from '@renderer/components/ui/dialog'
import { Button } from '@renderer/components/ui/button'
import { cn } from '@renderer/lib/utils'
import type { DeviceAnalysis, InterfaceStatus } from '../../../shared/types'

export type AnalysisSource = 'ai' | 'local'

interface DeviceAnalysisPanelProps {
  open: boolean
  onOpenChange: (open: boolean) => void
  loading: boolean
  error: string | null
  analysis: DeviceAnalysis | null
  source: AnalysisSource
}

const STATUS_STYLES: Record<InterfaceStatus, string> = {
  up: 'bg-success/15 text-success',
  down: 'bg-destructive/15 text-destructive',
  'admin-down': 'bg-muted text-muted-foreground',
  unknown: 'bg-muted text-muted-foreground'
}

export default function DeviceAnalysisPanel({
  open,
  onOpenChange,
  loading,
  error,
  analysis,
  source
}: DeviceAnalysisPanelProps): React.JSX.Element {
  const [exporting, setExporting] = useState(false)

  async function handleExportJson(): Promise<void> {
    if (!analysis) return
    setExporting(true)
    try {
      const name = `${analysis.hostname !== 'unknown' ? analysis.hostname : 'device'}-analysis.json`
      await window.api.files.saveText(name, JSON.stringify(analysis, null, 2))
    } finally {
      setExporting(false)
    }
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="max-w-3xl">
        <div className="mb-3 flex items-center justify-between">
          <DialogTitle className="flex items-center gap-2 text-sm font-semibold">
            {source === 'local' ? (
              <Zap className="h-4 w-4 text-primary" />
            ) : (
              <Radar className="h-4 w-4 text-primary" />
            )}
            Device Analysis
            {!loading && analysis && (
              <span className="rounded-full border border-border px-2 py-0.5 font-mono text-[10px] font-normal uppercase tracking-wide text-muted-foreground">
                {source === 'local' ? 'Quick scan' : 'AI'}
              </span>
            )}
          </DialogTitle>
          {analysis && (
            <Button size="sm" variant="outline" onClick={handleExportJson} disabled={exporting}>
              <Download className="mr-1.5 h-3.5 w-3.5" /> Export JSON
            </Button>
          )}
        </div>

        {loading && (
          <div className="flex flex-col items-center justify-center gap-2 py-16 text-sm text-muted-foreground">
            <Loader2 className="h-5 w-5 animate-spin text-primary" />
            Analyzing session output...
          </div>
        )}

        {!loading && error && (
          <div className="flex flex-col items-center gap-2 py-16 text-center text-sm text-destructive">
            <AlertTriangle className="h-5 w-5" />
            {error}
          </div>
        )}

        {!loading && !error && analysis && (
          <div className="max-h-[70vh] space-y-5 overflow-y-auto pr-1">
            <div className="flex flex-wrap gap-2">
              <Badge label="Vendor" value={analysis.vendor} />
              <Badge label="Model" value={analysis.model} />
              <Badge label="OS" value={analysis.osVersion} />
              <Badge label="Hostname" value={analysis.hostname} />
            </div>

            {analysis.interfaces.length > 0 && (
              <section>
                <h3 className="mb-2 font-mono text-[10px] font-medium uppercase tracking-[0.14em] text-muted-foreground">
                  Interfaces
                </h3>
                <div className="overflow-hidden rounded-lg border border-border">
                  <table className="w-full text-left text-xs">
                    <thead className="bg-accent text-muted-foreground">
                      <tr>
                        <th className="px-3 py-2 font-medium">Name</th>
                        <th className="px-3 py-2 font-medium">Status</th>
                        <th className="px-3 py-2 font-medium">IP address</th>
                        <th className="px-3 py-2 font-medium">Description</th>
                      </tr>
                    </thead>
                    <tbody>
                      {analysis.interfaces.map((iface, i) => (
                        <tr key={i} className="border-t border-border">
                          <td className="px-3 py-2 font-mono">{iface.name}</td>
                          <td className="px-3 py-2">
                            <span
                              className={cn(
                                'rounded-full px-2 py-0.5 text-[11px] font-medium',
                                STATUS_STYLES[iface.status]
                              )}
                            >
                              {iface.status}
                            </span>
                          </td>
                          <td className="px-3 py-2 font-mono text-muted-foreground">
                            {iface.ipAddress ?? '—'}
                          </td>
                          <td className="px-3 py-2 text-muted-foreground">
                            {iface.description ?? '—'}
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              </section>
            )}

            <section>
              <h3 className="mb-2 flex items-center gap-1.5 font-mono text-[10px] font-medium uppercase tracking-[0.14em] text-muted-foreground">
                <Network className="h-3.5 w-3.5" /> Neighbor topology
              </h3>
              {analysis.neighbors.length > 0 ? (
                <NeighborDiagram hostname={analysis.hostname} neighbors={analysis.neighbors} />
              ) : (
                <p className="rounded-lg border border-dashed border-border p-4 text-center text-xs text-muted-foreground">
                  No CDP/LLDP neighbor data found in this session.
                </p>
              )}
            </section>

            {analysis.notes.length > 0 && (
              <section>
                <h3 className="mb-2 font-mono text-[10px] font-medium uppercase tracking-[0.14em] text-muted-foreground">
                  Notes
                </h3>
                <ul className="list-inside list-disc space-y-1 text-xs text-foreground">
                  {analysis.notes.map((note, i) => (
                    <li key={i}>{note}</li>
                  ))}
                </ul>
              </section>
            )}
          </div>
        )}
      </DialogContent>
    </Dialog>
  )
}

function Badge({ label, value }: { label: string; value: string }): React.JSX.Element {
  return (
    <span className="inline-flex items-center gap-1.5 rounded-md border border-border bg-accent px-2.5 py-1 text-xs">
      <span className="text-muted-foreground">{label}</span>
      <span className="font-mono font-medium">{value}</span>
    </span>
  )
}

function NeighborDiagram({
  hostname,
  neighbors
}: {
  hostname: string
  neighbors: { localPort: string; remoteDevice: string; remotePort: string }[]
}): React.JSX.Element {
  const width = 640
  const height = 260
  const centerX = width / 2
  const centerY = height / 2
  const radius = Math.min(width, height) / 2 - 70

  const nodes = useMemo(() => {
    const count = neighbors.length
    return neighbors.map((n, i) => {
      const angle = (2 * Math.PI * i) / count - Math.PI / 2
      return {
        ...n,
        x: centerX + radius * Math.cos(angle),
        y: centerY + radius * Math.sin(angle)
      }
    })
  }, [neighbors, centerX, centerY, radius])

  return (
    <div className="overflow-x-auto rounded-lg border border-border bg-accent/40">
      <svg width={width} height={height} className="mx-auto block min-w-[560px]">
        {nodes.map((n, i) => (
          <g key={i}>
            <line x1={centerX} y1={centerY} x2={n.x} y2={n.y} stroke="hsl(var(--border))" strokeWidth={1.5} />
            <text
              x={(centerX + n.x) / 2}
              y={(centerY + n.y) / 2 - 6}
              textAnchor="middle"
              className="fill-muted-foreground font-mono"
              fontSize={9}
            >
              {n.localPort || '?'} ↔ {n.remotePort || '?'}
            </text>
          </g>
        ))}

        {nodes.map((n, i) => (
          <g key={`node-${i}`} transform={`translate(${n.x}, ${n.y})`}>
            <rect x={-60} y={-16} width={120} height={32} rx={4} className="fill-card stroke-border" strokeWidth={1} />
            <text textAnchor="middle" dy={4} fontSize={10} className="fill-foreground font-mono" fontWeight={500}>
              {truncate(n.remoteDevice, 18)}
            </text>
          </g>
        ))}

        <g transform={`translate(${centerX}, ${centerY})`}>
          <rect x={-70} y={-20} width={140} height={40} rx={6} className="fill-primary" />
          <text textAnchor="middle" dy={5} fontSize={11} fontWeight={600} className="fill-primary-foreground font-mono">
            {truncate(hostname === 'unknown' ? 'This device' : hostname, 20)}
          </text>
        </g>
      </svg>
    </div>
  )
}

function truncate(text: string, max: number): string {
  return text.length > max ? `${text.slice(0, max - 1)}…` : text
}
