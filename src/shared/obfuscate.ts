/**
 * Sanitizes terminal output before it is sent to any external AI provider.
 * Nothing here is optional: this is the last line of defense between a
 * customer's running-config and a third-party LLM endpoint.
 */

const IPV4_RE = /\b(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})\b/g

// RFC 1918 private ranges are left untouched since they carry no meaning
// outside the customer's own network and are frequently needed for context.
function isRfc1918(a: number, b: number): boolean {
  if (a === 10) return true
  if (a === 172 && b >= 16 && b <= 31) return true
  if (a === 192 && b === 168) return true
  return false
}

function maskIpv4(text: string): string {
  return text.replace(IPV4_RE, (match, a, b, c, d) => {
    const octets = [a, b, c, d].map(Number)
    if (octets.some((o) => o > 255)) return match
    if (isRfc1918(octets[0], octets[1])) return match
    return '[REDACTED_IP]'
  })
}

// Covers common CLI patterns: "password foo", "passwd: foo", cisco
// "secret 5 $1$...", "enable password bar", key=value pairs, etc.
const PASSWORD_PATTERNS: RegExp[] = [
  /\b(pass(?:word)?|pwd|secret)\s*[:=]?\s+\S+/gi,
  /\b(enable\s+(?:secret|password))\s+\S+\s+\S+/gi,
  /\b(enable\s+(?:secret|password))\s+\S+/gi,
  /-p\s+\S+/g
]

function maskPasswords(text: string): string {
  let out = text
  for (const re of PASSWORD_PATTERNS) {
    out = out.replace(re, (_match, group1) => {
      const label = typeof group1 === 'string' ? group1 : 'password'
      return `${label} [REDACTED_PASSWORD]`
    })
  }
  return out
}

// PEM-style key blocks (SSH, TLS, PGP, ...)
const PEM_BLOCK_RE = /-----BEGIN [^-]+-----[\s\S]*?-----END [^-]+-----/g

// Long base64/hex blobs commonly used for PSKs, hashes, and API tokens.
const LONG_TOKEN_RE = /\b[A-Za-z0-9+/=_-]{32,}\b/g

function maskKeys(text: string): string {
  let out = text.replace(PEM_BLOCK_RE, '[REDACTED_CRYPTO_KEY]')
  out = out.replace(LONG_TOKEN_RE, '[REDACTED_TOKEN]')
  return out
}

export function obfuscateTerminalBuffer(raw: string): string {
  let sanitized = raw
  sanitized = maskKeys(sanitized)
  sanitized = maskPasswords(sanitized)
  sanitized = maskIpv4(sanitized)
  return sanitized
}
