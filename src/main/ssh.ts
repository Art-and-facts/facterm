import { Client, type ClientChannel, type ConnectConfig } from 'ssh2'
import { readFileSync } from 'fs'
import type { WebContents } from 'electron'
import type { SessionProfile } from '../shared/types'
import { createSftpBackend } from './fs/sftp'
import type { FileBackend } from './fs/backend'
import { makeEmitter, type LiveSession } from './sessions'
import * as store from './store'

const crlf = (s: string): string => s.replace(/\r?\n/g, '\r\n')

/**
 * Collects answers to keyboard-interactive prompts (password, OTP, ...)
 * straight from the terminal, so a session with no stored password still
 * works: the server's prompt is printed and the user types the answer.
 */
class PromptSession {
  private buffer = ''
  private echo = false
  private pending: { finish: (answer: string) => void } | null = null

  constructor(private readonly print: (text: string) => void) {}

  get active(): boolean {
    return this.pending !== null
  }

  ask(prompt: string, echo: boolean): Promise<string> {
    this.buffer = ''
    this.echo = echo
    this.print(crlf(prompt))
    return new Promise((resolve) => {
      this.pending = {
        finish: (answer) => {
          this.pending = null
          resolve(answer)
        }
      }
    })
  }

  input(data: string): void {
    for (const ch of data) {
      if (!this.pending) return
      if (ch === '\r' || ch === '\n') {
        this.print('\r\n')
        this.pending.finish(this.buffer)
      } else if (ch === '\x7f' || ch === '\b') {
        if (this.buffer.length) {
          this.buffer = this.buffer.slice(0, -1)
          if (this.echo) this.print('\b \b')
        }
      } else if (ch >= ' ') {
        this.buffer += ch
        if (this.echo) this.print(ch)
      }
    }
  }
}

export function openSsh(
  sessionId: string,
  profile: SessionProfile,
  sender: WebContents,
  cols: number,
  rows: number
): LiveSession {
  const out = makeEmitter(sender, sessionId)
  const client = new Client()
  const prompts = new PromptSession((t) => out.data(t))
  let channel: ClientChannel | null = null
  let backendPromise: Promise<FileBackend> | null = null
  let ended = false
  let hostKeyProblem: string | null = null

  const hostKey = `${profile.host}:${profile.port}`
  const fail = (message: string): void => {
    if (ended) return
    ended = true
    out.data(`\r\n\x1b[31m${message}\x1b[0m\r\n`)
    out.status('error', message)
    client.end()
  }

  out.status('connecting')
  out.data(`\x1b[2mConnecting to ${profile.username}@${profile.host}:${profile.port} …\x1b[0m\r\n`)

  client
    .on('banner', (msg) => out.data(crlf(msg)))
    .on('keyboard-interactive', async (_name, instructions, _lang, items, finish) => {
      const answers: string[] = []
      if (instructions) out.data(crlf(instructions) + '\r\n')
      for (const item of items) {
        // Answer password prompts from the saved profile when we have one.
        if (profile.password && /pass(word|code)/i.test(item.prompt) && !answers.length) {
          answers.push(profile.password)
        } else {
          answers.push(await prompts.ask(item.prompt, Boolean(item.echo)))
        }
      }
      finish(answers)
    })
    .on('ready', () => {
      client.shell({ cols, rows, term: 'xterm-256color' }, (err, ch) => {
        if (err) return fail(err.message)
        channel = ch
        ch.on('data', (data: Buffer) => out.data(data.toString('utf8')))
        ch.stderr.on('data', (data: Buffer) => out.data(data.toString('utf8')))
        ch.on('close', () => {
          if (ended) return
          ended = true
          out.status('closed')
          client.end()
        })
        out.status('connected')
      })
    })
    .on('error', (err) => {
      fail(hostKeyProblem ?? (err as Error & { level?: string }).message)
    })
    .on('close', () => {
      if (ended) return
      ended = true
      out.status('closed')
    })

  const config: ConnectConfig = {
    host: profile.host,
    port: profile.port,
    username: profile.username,
    readyTimeout: 20000,
    keepaliveInterval: 15000,
    tryKeyboard: true,
    hostHash: 'sha256',
    // Trust on first use: remember the first key seen for a host and refuse
    // to connect if it ever changes (possible man-in-the-middle).
    hostVerifier: (hash: string) => {
      const fingerprint = `SHA256:${Buffer.from(hash, 'hex').toString('base64').replace(/=+$/, '')}`
      const known = store.getKnownHost(hostKey)
      if (!known) {
        store.setKnownHost(hostKey, fingerprint)
        out.data(`\x1b[33mNew host key trusted on first use: ${fingerprint}\x1b[0m\r\n`)
        return true
      }
      if (known === fingerprint) return true
      hostKeyProblem =
        `HOST KEY CHANGED for ${hostKey}. Expected ${known}, got ${fingerprint}. ` +
        'Connection refused: this may be a man-in-the-middle attack.'
      return false
    }
  }

  try {
    if (profile.authMethod === 'privateKey' && profile.privateKeyPath) {
      config.privateKey = readFileSync(profile.privateKeyPath)
      if (profile.passphrase) config.passphrase = profile.passphrase
    } else if (profile.authMethod === 'agent') {
      config.agent = process.env.SSH_AUTH_SOCK
      if (!config.agent) throw new Error('SSH_AUTH_SOCK is not set: no SSH agent is running.')
    } else if (profile.password) {
      config.password = profile.password
    }
    client.connect(config)
  } catch (err) {
    queueMicrotask(() => fail((err as Error).message))
  }

  return {
    write: (data) => (prompts.active ? prompts.input(data) : channel?.write(data)),
    resize: (c, r) => channel?.setWindow(r, c, 0, 0),
    close: () => {
      ended = true
      channel?.end()
      client.end()
    },
    backend: async () => {
      if (!channel) return null
      backendPromise ??= createSftpBackend(client)
      return backendPromise.catch((err) => {
        backendPromise = null
        throw err
      })
    }
  }
}
