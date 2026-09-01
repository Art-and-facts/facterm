import type { DeviceAnalysis, DeviceInterface, InterfaceStatus } from './types'

/**
 * A fast, offline, zero-cost first pass over terminal output, run entirely
 * with regexes against a handful of well-standardized "show" command
 * formats. This is the "classic parser" half of the hybrid pipeline — the
 * AI-backed analyzeDevice() in main/ai.ts is the fallback for anything
 * this doesn't recognize, not a replacement for it.
 */
export interface QuickScanResult extends DeviceAnalysis {
  matched: boolean
}

const VENDOR_SIGNATURES: { vendor: string; pattern: RegExp }[] = [
  { vendor: 'Cisco', pattern: /Cisco (IOS|IOS-XE|IOS XE|NX-OS)\b/i },
  { vendor: 'Juniper', pattern: /JUNOS|Juniper Networks/i },
  { vendor: 'Huawei', pattern: /Huawei Versatile Routing Platform|\bVRP\s*\(R\)/i },
  { vendor: 'Arista', pattern: /Arista Networks EOS/i },
  { vendor: 'MikroTik', pattern: /RouterOS/i },
  { vendor: 'Fortinet', pattern: /FortiOS/i }
]

function detectVendor(buffer: string): string | null {
  for (const { vendor, pattern } of VENDOR_SIGNATURES) {
    if (pattern.test(buffer)) return vendor
  }
  return null
}

// Matches a trailing CLI prompt line like "router1#" or "switch>" — the
// hostname convention shared by Cisco, Huawei, and most CLI-driven gear.
function detectHostname(buffer: string): string | null {
  const match = buffer.match(/\n([A-Za-z0-9._-]{1,32})[>#]\s*$/)
  return match ? match[1] : null
}

function normalizeStatus(raw: string): InterfaceStatus {
  const s = raw.toLowerCase()
  if (s.startsWith('admin')) return 'admin-down'
  if (s === 'up') return 'up'
  if (s === 'down') return 'down'
  return 'unknown'
}

// Cisco IOS "show ip interface brief":
// Interface              IP-Address      OK? Method Status                Protocol
// GigabitEthernet0/1     10.0.0.1        YES manual up                    up
const CISCO_IFACE_BRIEF_RE =
  /^(\S+)\s+(\d{1,3}(?:\.\d{1,3}){3}|unassigned)\s+\S+\s+\S+\s+(up|down|administratively down)\s+(up|down)\s*$/gim

function parseCiscoInterfaceBrief(buffer: string): DeviceInterface[] {
  const interfaces: DeviceInterface[] = []
  CISCO_IFACE_BRIEF_RE.lastIndex = 0
  let m: RegExpExecArray | null
  while ((m = CISCO_IFACE_BRIEF_RE.exec(buffer))) {
    const [, name, ip, status] = m
    interfaces.push({
      name,
      status: normalizeStatus(status),
      ipAddress: ip.toLowerCase() === 'unassigned' ? null : ip,
      description: null
    })
  }
  return interfaces
}

// Juniper "show interfaces terse":
// ge-0/0/0.0             up    up   inet     10.0.0.1/24
const JUNIPER_IFACE_TERSE_RE =
  /^(\S+)\s+(up|down)\s+(up|down)(?:\s+inet\s+(\d{1,3}(?:\.\d{1,3}){3})\/\d+)?/gim

function parseJuniperInterfacesTerse(buffer: string): DeviceInterface[] {
  const interfaces: DeviceInterface[] = []
  JUNIPER_IFACE_TERSE_RE.lastIndex = 0
  let m: RegExpExecArray | null
  while ((m = JUNIPER_IFACE_TERSE_RE.exec(buffer))) {
    const [, name, adminStatus, linkStatus, ip] = m
    interfaces.push({
      name,
      status: adminStatus === 'down' ? 'admin-down' : normalizeStatus(linkStatus),
      ipAddress: ip ?? null,
      description: null
    })
  }
  return interfaces
}

/**
 * Returns null when nothing recognizable was found — callers should fall
 * back to the AI-based analyzeDevice() in that case.
 */
export function quickParseDevice(buffer: string): QuickScanResult | null {
  const vendor = detectVendor(buffer)
  const hostname = detectHostname(buffer)

  let interfaces: DeviceInterface[] = []
  if (/Interface\s+IP-Address\s+OK\?/i.test(buffer)) {
    interfaces = parseCiscoInterfaceBrief(buffer)
  } else if (/Admin\s+Link\s+Proto/i.test(buffer)) {
    interfaces = parseJuniperInterfacesTerse(buffer)
  }

  const matched = Boolean(vendor || hostname || interfaces.length > 0)
  if (!matched) return null

  return {
    vendor: vendor ?? 'unknown',
    model: 'unknown',
    osVersion: 'unknown',
    hostname: hostname ?? 'unknown',
    interfaces,
    neighbors: [],
    notes:
      interfaces.length === 0
        ? ['Recognized a device prompt but no supported interface table (Cisco "show ip interface brief" / Juniper "show interfaces terse"). Try Analyze for AI-based parsing.']
        : [],
    matched: true
  }
}
