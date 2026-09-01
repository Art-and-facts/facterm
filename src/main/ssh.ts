import { Client, type ClientChannel } from 'ssh2'
import { randomUUID } from 'crypto'
import { readFileSync } from 'fs'
import type { WebContents } from 'electron'
import type { SshProfile } from '../shared/types'
import { safeSend } from './safeSend'

interface Session {
  client: Client
  channel: ClientChannel | null
}

const sessions = new Map<string, Session>()

export function connect(
  profile: SshProfile,
  sender: WebContents,
  cols: number,
  rows: number
): Promise<string> {
  return new Promise((resolve, reject) => {
    const sessionId = randomUUID()
    const client = new Client()

    client
      .on('ready', () => {
        client.shell({ cols, rows, term: 'xterm-256color' }, (err, channel) => {
          if (err) {
            reject(err)
            client.end()
            return
          }
          sessions.set(sessionId, { client, channel })

          channel.on('data', (data: Buffer) => {
            safeSend(sender, 'terminal:data', { sessionId, data: data.toString('utf8') })
          })
          channel.on('close', () => {
            safeSend(sender, 'terminal:closed', { sessionId })
            sessions.delete(sessionId)
            client.end()
          })

          resolve(sessionId)
        })
      })
      .on('error', (err) => {
        safeSend(sender, 'terminal:closed', { sessionId, error: err.message })
        sessions.delete(sessionId)
        reject(err)
      })

    const connectConfig: Record<string, unknown> = {
      host: profile.host,
      port: profile.port,
      username: profile.username,
      readyTimeout: 15000
    }

    if (profile.authMethod === 'privateKey' && profile.privateKeyPath) {
      connectConfig.privateKey = readFileSync(profile.privateKeyPath)
      if (profile.passphrase) connectConfig.passphrase = profile.passphrase
    } else {
      connectConfig.password = profile.password
    }

    client.connect(connectConfig)
  })
}

export function write(sessionId: string, data: string): void {
  sessions.get(sessionId)?.channel?.write(data)
}

export function resize(sessionId: string, cols: number, rows: number): void {
  sessions.get(sessionId)?.channel?.setWindow(rows, cols, 0, 0)
}

export function disconnect(sessionId: string): void {
  const session = sessions.get(sessionId)
  if (!session) return
  session.channel?.end()
  session.client.end()
  sessions.delete(sessionId)
}

export function disconnectAll(): void {
  for (const id of Array.from(sessions.keys())) disconnect(id)
}
