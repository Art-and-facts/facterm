import type { SessionProfile } from '../../shared/types'
import type { IO, Interpreter } from './session'
import type { VFS } from './vfs'

interface Iface {
  name: string
  ip: string | null
  mask: string
  shut: boolean
  /** Is anything plugged in? A no-shutdown port without a cable stays down/down. */
  cable: boolean
  desc: string
}

type Mode = 'user' | 'priv' | 'config' | 'config-if'

const hashOf = (s: string): number =>
  [...s].reduce((h, ch) => Math.imul(h ^ ch.charCodeAt(0), 16777619) >>> 0, 2166136261)

/** A small Cisco IOS–style CLI. SIMULATED: state lives in memory only. */
export class CiscoCli implements Interpreter {
  vfs: VFS | undefined = undefined
  private mode: Mode = 'user'
  private host: string
  private isSwitch: boolean
  private ifaces: Iface[]
  private current: Iface | null = null
  private stop: (() => void) | null = null
  private readonly boot = Date.now() - (3 + Math.floor(Math.random() * 40)) * 86_400_000

  constructor(profile: SessionProfile) {
    this.host = (profile.name || 'Router').replace(/\s+/g, '-')
    this.isSwitch = /sw/i.test(this.host)
    const ip = /^\d+\.\d+\.\d+\.\d+$/.test(profile.host) ? profile.host : '10.20.0.2'
    const i = (
      name: string,
      addr: string | null,
      desc = '',
      cable = true,
      shut = false,
      mask = '255.255.255.0'
    ): Iface => ({
      name,
      ip: addr,
      mask,
      shut,
      cable,
      desc
    })
    this.ifaces = this.isSwitch
      ? [
          i('GigabitEthernet1/0/1', null, 'to web-01'),
          i('GigabitEthernet1/0/2', null, 'to db-01'),
          i('GigabitEthernet1/0/3', null, '', false),
          i('GigabitEthernet1/0/4', null, 'spare', true, true),
          i('GigabitEthernet1/0/24', null, 'uplink to edge-rtr-01'),
          i('Vlan1', ip)
        ]
      : [
          i('GigabitEthernet0/0', ip, 'LAN'),
          i('GigabitEthernet0/1', '203.0.113.2', 'WAN uplink', true, false, '255.255.255.252'),
          i('GigabitEthernet0/2', null, '', false, true),
          i('Loopback0', '10.255.0.1', 'router-id', true, false, '255.255.255.255')
        ]
  }

  setSize(): void {}

  banner(): string {
    return (
      '\x1b[1;33mSIMULATED SESSION: ' +
      this.host +
      '\x1b[0m\x1b[2m (no real device is contacted)\x1b[0m\n' +
      '\nUser Access Verification\n\n'
    )
  }

  prompt(): string {
    const suffix = { user: '>', priv: '#', config: '(config)#', 'config-if': '(config-if)#' }[
      this.mode
    ]
    return this.host + suffix
  }

  interrupt(): void {
    this.stop?.()
    this.stop = null
  }

  complete(line: string): { start: number; options: string[] } {
    const words = line.split(/\s+/)
    if (words.length > 1)
      return { start: line.length - words[words.length - 1].length, options: [] }
    const all =
      this.mode === 'config-if'
        ? ['description', 'end', 'exit', 'ip', 'no', 'shutdown']
        : this.mode === 'config'
          ? ['end', 'exit', 'hostname', 'interface', 'ip', 'no']
          : [
              'clear',
              'configure',
              'copy',
              'disable',
              'enable',
              'exit',
              'ping',
              'show',
              'terminal',
              'write'
            ]
    return { start: 0, options: all.filter((c) => c.startsWith(words[0].toLowerCase())) }
  }

  private status(f: Iface): { status: string; proto: string } {
    if (f.shut) return { status: 'administratively down', proto: 'down' }
    if (!f.cable) return { status: 'down', proto: 'down' }
    return { status: 'up', proto: 'up' }
  }

  private findIface(text: string): Iface | undefined {
    const t = text.toLowerCase().replace(/\s+/g, '')
    const m = /^([a-z]+)(.*)$/.exec(t)
    if (!m) return undefined
    return this.ifaces.find((f) => {
      const fm = /^([a-z]+)(.*)$/.exec(f.name.toLowerCase())!
      return fm[2] === m[2] && fm[1].startsWith(m[1])
    })
  }

  run(line: string, io: IO): void {
    const words = line.trim().split(/\s+/)
    const is = (i: number, full: string): boolean =>
      (words[i] ?? '').length > 0 && full.startsWith(words[i].toLowerCase())
    const done = (text = ''): void => {
      if (text) io.write(text.endsWith('\n') ? text : text + '\n')
      io.end()
    }
    const invalid = (): void =>
      done(`${' '.repeat(this.prompt().length)}^\n% Invalid input detected at '^' marker.\n`)

    if (words[0] === '?')
      return done('Exec commands:\n  configure  enable  exit  ping  show  terminal  write')

    // Mode-independent exits.
    if (is(0, 'end') && this.mode !== 'user' && this.mode !== 'priv' && words[0].length >= 3) {
      this.mode = 'priv'
      this.current = null
      return done()
    }
    if (is(0, 'exit') || is(0, 'logout')) {
      if (this.mode === 'config-if') {
        this.mode = 'config'
        this.current = null
        return done()
      }
      if (this.mode === 'config') {
        this.mode = 'priv'
        return done()
      }
      return io.exit()
    }

    if (this.mode === 'config-if' && this.current) {
      const f = this.current
      const no = words[0].toLowerCase() === 'no'
      const w = no ? words.slice(1) : words
      const cmd = (w[0] ?? '').toLowerCase()
      if ('shutdown'.startsWith(cmd) && cmd.length >= 2) {
        f.shut = !no
        return done()
      }
      if (cmd === 'description') {
        f.desc = no ? '' : w.slice(1).join(' ')
        return done()
      }
      if (cmd === 'ip' && 'address'.startsWith((w[1] ?? 'x').toLowerCase())) {
        if (no) {
          f.ip = null
          return done()
        }
        if (!/^\d+\.\d+\.\d+\.\d+$/.test(w[2] ?? '') || !/^\d+\.\d+\.\d+\.\d+$/.test(w[3] ?? ''))
          return done('% Incomplete command.')
        f.ip = w[2]
        f.mask = w[3]
        return done()
      }
      return invalid()
    }

    if (this.mode === 'config') {
      if (is(0, 'hostname') && words[1]) {
        this.host = words[1]
        return done()
      }
      if (is(0, 'interface') && words.length > 1) {
        const f = this.findIface(words.slice(1).join(''))
        if (!f)
          return done(
            `${' '.repeat(this.prompt().length + 10)}^\n% Invalid input detected at '^' marker.`
          )
        this.current = f
        this.mode = 'config-if'
        return done()
      }
      if (words[0] === 'ip' || words[0] === 'no' || is(0, 'enable') || is(0, 'username'))
        return done()
      return invalid()
    }

    // user / privileged exec
    if (is(0, 'enable') && words[0].length >= 2) {
      if (this.mode === 'user') this.mode = 'priv'
      return done()
    }
    if (is(0, 'disable') && words[0].length >= 4) {
      this.mode = 'user'
      return done()
    }
    if (is(0, 'configure') && words[0].length >= 4) {
      if (this.mode === 'user') return done("% Invalid input detected at '^' marker.")
      this.mode = 'config'
      return done('Enter configuration commands, one per line.  End with CNTL/Z.')
    }
    if (is(0, 'terminal')) return done()
    if (is(0, 'write') || (is(0, 'copy') && /run/i.test(words[1] ?? ''))) {
      return done('Building configuration...\n[OK]')
    }
    if (is(0, 'ping') && words[0].length >= 2) return this.ping(words[1], io)
    if (is(0, 'show') && words[0].length >= 2) return done(this.show(words.slice(1), invalid))
    return invalid()
  }

  private show(words: string[], invalid: () => void): string {
    const is = (i: number, full: string): boolean =>
      (words[i] ?? '').length > 0 && full.startsWith(words[i].toLowerCase())
    if (is(0, 'version')) return this.version()
    if (is(0, 'clock'))
      return `*${new Date().toISOString().slice(11, 19)}.000 UTC ${new Date().toDateString()}`
    if (is(0, 'ip') && is(1, 'interface') && is(2, 'brief')) return this.ipBrief()
    if (is(0, 'ip') && is(1, 'route')) return this.route()
    if (is(0, 'running-config') || is(0, 'run'))
      return this.mode === 'user' ? this.denied() : this.runningConfig()
    if (is(0, 'vlan') && this.isSwitch) return this.vlan()
    if (is(0, 'cdp') && is(1, 'neighbors')) return this.cdp()
    if (is(0, 'interfaces') && is(1, 'status') && this.isSwitch) return this.ifStatus()
    invalid()
    return ''
  }

  private denied(): string {
    return "% Invalid input detected at '^' marker."
  }

  private ipBrief(): string {
    const pad = (s: string, n: number): string => s.padEnd(n)
    const rows = this.ifaces.map((f) => {
      const { status, proto } = this.status(f)
      return `${pad(f.name, 23)}${pad(f.ip ?? 'unassigned', 16)}YES ${pad(f.ip ? 'manual' : 'unset', 7)}${pad(status, 22)}${proto}`
    })
    return [
      'Interface              IP-Address      OK? Method Status                Protocol',
      ...rows
    ].join('\n')
  }

  private version(): string {
    const up = Math.floor((Date.now() - this.boot) / 60000)
    const model = this.isSwitch ? 'WS-C3750X-24T-S' : 'CISCO2911/K9'
    return [
      `Cisco IOS Software, ${this.isSwitch ? 'C3750E' : 'C2900'} Software (${this.isSwitch ? 'C3750E-UNIVERSALK9-M' : 'C2900-UNIVERSALK9-M'}), Version 15.7(3)M4, RELEASE SOFTWARE (fc2)`,
      'Technical Support: http://www.cisco.com/techsupport',
      'Copyright (c) 1986-2019 by Cisco Systems, Inc.',
      '',
      'ROM: System Bootstrap, Version 15.0(1r)M16, RELEASE SOFTWARE (fc1)',
      '',
      `${this.host} uptime is ${Math.floor(up / 10080)} weeks, ${Math.floor((up % 10080) / 1440)} days, ${Math.floor((up % 1440) / 60)} hours, ${up % 60} minutes`,
      'System returned to ROM by power-on',
      `System image file is "flash:${this.isSwitch ? 'c3750e-universalk9-mz.152-4.E8.bin' : 'c2900-universalk9-mz.SPA.157-3.M4.bin'}"`,
      '',
      `cisco ${model} (revision 1.0) with 483328K/40960K bytes of memory.`,
      `Processor board ID FTX${1000 + (hashOf(this.host) % 8999)}ABCD`,
      `${this.ifaces.filter((f) => /^Gig/.test(f.name)).length} Gigabit Ethernet interfaces`,
      '255K bytes of non-volatile configuration memory.',
      '',
      'Configuration register is 0x2102'
    ].join('\n')
  }

  private route(): string {
    const lan = this.ifaces.find((f) => f.ip && !f.shut && f.name !== 'Loopback0')
    const net = lan?.ip?.replace(/\.\d+$/, '.0') ?? '10.20.0.0'
    return [
      'Codes: L - local, C - connected, S - static, O - OSPF, B - BGP',
      '',
      'Gateway of last resort is 203.0.113.1 to network 0.0.0.0',
      '',
      'S*    0.0.0.0/0 [1/0] via 203.0.113.1',
      `      ${net.replace(/\.0$/, '.0')}/24 is subnetted, 1 subnets`,
      `C        ${net} is directly connected, ${lan?.name ?? 'Vlan1'}`,
      `L        ${lan?.ip ?? '10.20.0.1'}/32 is directly connected, ${lan?.name ?? 'Vlan1'}`
    ].join('\n')
  }

  private runningConfig(): string {
    const out = [
      'Building configuration...',
      '',
      'Current configuration : 1534 bytes',
      '!',
      'version 15.7',
      'service timestamps debug datetime msec',
      'service password-encryption',
      '!',
      `hostname ${this.host}`,
      '!'
    ]
    for (const f of this.ifaces) {
      out.push(`interface ${f.name}`)
      if (f.desc) out.push(` description ${f.desc}`)
      out.push(f.ip ? ` ip address ${f.ip} ${f.mask}` : ' no ip address')
      if (f.shut) out.push(' shutdown')
      out.push('!')
    }
    out.push(
      'ip route 0.0.0.0 0.0.0.0 203.0.113.1',
      '!',
      'line vty 0 4',
      ' login local',
      ' transport input ssh',
      '!',
      'end'
    )
    return out.join('\n')
  }

  private vlan(): string {
    const ports = this.ifaces
      .filter((f) => f.name.startsWith('Gig'))
      .map((f) => f.name.replace('GigabitEthernet', 'Gi'))
      .join(', ')
    return [
      'VLAN Name                             Status    Ports',
      '---- -------------------------------- --------- -------------------------------',
      `1    default                          active    ${ports}`,
      '10   servers                          active    ',
      '99   mgmt                             active    '
    ].join('\n')
  }

  private cdp(): string {
    return [
      'Capability Codes: R - Router, T - Trans Bridge, B - Source Route Bridge',
      '                  S - Switch, H - Host, I - IGMP, r - Repeater',
      '',
      'Device ID        Local Intrfce     Holdtme    Capability  Platform  Port ID',
      this.isSwitch
        ? 'edge-rtr-01      Gig 1/0/24        150              R   CISCO2911 Gig 0/0'
        : 'core-sw-01       Gig 0/0           150            S I   WS-C3750X Gig 1/0/24'
    ].join('\n')
  }

  private ifStatus(): string {
    return [
      'Port      Name               Status       Vlan       Duplex  Speed Type',
      ...this.ifaces
        .filter((f) => f.name.startsWith('Gig'))
        .map((f) => {
          const st = f.shut ? 'disabled' : f.cable ? 'connected' : 'notconnect'
          return `${f.name.replace('GigabitEthernet', 'Gi').padEnd(9)} ${f.desc.slice(0, 18).padEnd(18)} ${st.padEnd(12)} 1          ${f.cable && !f.shut ? 'a-full' : 'auto'}  ${f.cable && !f.shut ? 'a-1000' : 'auto'} 10/100/1000BaseTX`
        })
    ].join('\n')
  }

  private ping(target: string | undefined, io: IO): void {
    if (!target) {
      io.write('% Incomplete command.\n')
      return io.end()
    }
    const reachable = /^10\.20\.|^10\.255\.|^203\.0\.113\./.test(target)
    io.write(
      `\nType escape sequence to abort.\nSending 5, 100-byte ICMP Echos to ${target}, timeout is 2 seconds:\n`
    )
    let n = 0
    const timer = setInterval(() => {
      io.write(reachable ? '!' : '.')
      if (++n === 5) {
        clearInterval(timer)
        this.stop = null
        io.write(
          `\nSuccess rate is ${reachable ? '100 percent (5/5), round-trip min/avg/max = 1/2/4 ms' : '0 percent (0/5)'}\n`
        )
        io.end()
      }
    }, 250)
    this.stop = () => clearInterval(timer)
  }
}
