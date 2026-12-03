// What the AI integrations settings need that is not UI: the permission cascade, the setup text for each AI client
// and a line diff for the preview of a configuration file. No commands here, so it is safe to test and to import.

import type { Decision, Policy } from '@/bindings'

// ------------------------------------------------------------------ permissions

export type PolicyKey = keyof Policy

/** Sets one decision. Without read access nothing else can work, so `read: deny` forces write and delete to deny. */
export function withDecision(policy: Policy, key: PolicyKey, value: Decision): Policy {
  const next = { ...policy, [key]: value }
  return next.read === 'deny' ? { read: 'deny', write: 'deny', delete: 'deny' } : next
}

/** Write and delete are locked (shown as deny) while read is deny. */
export function isLocked(policy: Policy, key: PolicyKey): boolean {
  return key !== 'read' && policy.read === 'deny'
}

// ------------------------------------------------------------------ setup text

export type Os = 'windows' | 'unix'
export type ClientKind = 'claude_desktop' | 'claude_code' | 'codex' | 'gemini_cli' | 'vscode' | 'cursor' | 'custom'

export const CLIENT_KINDS: ClientKind[] = ['claude_code', 'claude_desktop', 'codex', 'gemini_cli', 'vscode', 'cursor', 'custom']

/** The clients whose file Zeima can write (after a preview). */
export const WRITABLE: ClientKind[] = ['claude_desktop', 'codex', 'gemini_cli']

export const TOKEN_ENV = 'ZEIMA_MCP_TOKEN'

export interface Launch {
  executable: string
  endpoint: string
  token: string
}

export function osOf(platform: string = typeof navigator === 'undefined' ? '' : navigator.userAgent): Os {
  return /win/i.test(platform) && !/darwin/i.test(platform) ? 'windows' : 'unix'
}

/** One shell word: left alone if it is plain, otherwise quoted for POSIX shells (single quotes) or Windows (double). */
export function quote(word: string, os: Os): string {
  if (word !== '' && /^[A-Za-z0-9_@%+=:,./\\-]+$/.test(word) && !(os === 'windows' && /[%^]/.test(word))) {
    // A bare backslash path is fine in Windows shells but an escape in POSIX ones.
    if (os === 'unix' && word.includes('\\')) return `'${word}'`
    return word
  }
  if (os === 'windows') return `"${word.replace(/"/g, '\\"')}"`
  return `'${word.replace(/'/g, `'\\''`)}'`
}

function words(parts: string[], os: Os) {
  return parts.map((p) => quote(p, os)).join(' ')
}

const stdioArgs = (l: Launch) => ['--mcp-stdio', '--endpoint', l.endpoint]

/** `claude mcp add`: the name comes before `-e`, which takes several values and would swallow it. */
export function claudeCodeCommand(l: Launch, os: Os): string {
  return words(
    ['claude', 'mcp', 'add', '--scope', 'user', '--transport', 'stdio', 'zeima', '-e', `${TOKEN_ENV}=${l.token}`, '--', l.executable, ...stdioArgs(l)],
    os,
  )
}

export function codexCommand(l: Launch, os: Os): string {
  return words(['codex', 'mcp', 'add', 'zeima', '--env', `${TOKEN_ENV}=${l.token}`, '--', l.executable, ...stdioArgs(l)], os)
}

export function geminiCommand(l: Launch, os: Os): string {
  return words(['gemini', 'mcp', 'add', '-s', 'user', '-e', `${TOKEN_ENV}=${l.token}`, 'zeima', l.executable, ...stdioArgs(l)], os)
}

/** `mcpServers` JSON as Claude Desktop, Gemini CLI and most other clients read it. The token is inline. */
export function mcpServersJson(l: Launch, name = 'zeima'): string {
  return JSON.stringify(
    { mcpServers: { [name]: { command: l.executable, args: stdioArgs(l), env: { [TOKEN_ENV]: l.token } } } },
    null,
    2,
  )
}

/** VS Code's user `mcp.json`: the token is asked for when the server starts, so the file has no secret. */
export function vscodeJson(l: Pick<Launch, 'executable' | 'endpoint'>): string {
  return JSON.stringify(
    {
      inputs: [{ type: 'promptString', id: 'zeima-token', description: 'Zeima AI integration token', password: true }],
      servers: {
        zeima: {
          type: 'stdio',
          command: l.executable,
          args: ['--mcp-stdio', '--endpoint', l.endpoint],
          env: { [TOKEN_ENV]: '${input:zeima-token}' },
        },
      },
    },
    null,
    2,
  )
}

/** The text to copy for a client (the one command or snippet that works without Zeima writing a file). */
export function copyText(client: ClientKind, l: Launch, os: Os): { kind: 'command' | 'json'; text: string } {
  switch (client) {
    case 'claude_code':
      return { kind: 'command', text: claudeCodeCommand(l, os) }
    case 'codex':
      return { kind: 'command', text: codexCommand(l, os) }
    case 'gemini_cli':
      return { kind: 'command', text: geminiCommand(l, os) }
    case 'vscode':
      return { kind: 'json', text: vscodeJson(l) }
    default:
      return { kind: 'json', text: mcpServersJson(l) }
  }
}

/** Replaces the token in text shown on screen. */
export function maskToken(text: string, token: string): string {
  return token ? text.split(token).join('••••••••') : text
}

// ------------------------------------------------------------------ line diff

export interface DiffLine {
  kind: 'same' | 'add' | 'del'
  text: string
}

/** Line diff by longest common subsequence; configuration files are small. */
export function lineDiff(before: string, after: string): DiffLine[] {
  const a = before === '' ? [] : before.replace(/\r\n/g, '\n').replace(/\n$/, '').split('\n')
  const b = after === '' ? [] : after.replace(/\r\n/g, '\n').replace(/\n$/, '').split('\n')
  const lcs: number[][] = Array.from({ length: a.length + 1 }, () => new Array<number>(b.length + 1).fill(0))
  for (let i = a.length - 1; i >= 0; i--)
    for (let j = b.length - 1; j >= 0; j--) lcs[i][j] = a[i] === b[j] ? lcs[i + 1][j + 1] + 1 : Math.max(lcs[i + 1][j], lcs[i][j + 1])
  const out: DiffLine[] = []
  let i = 0
  let j = 0
  while (i < a.length && j < b.length) {
    if (a[i] === b[j]) out.push({ kind: 'same', text: a[i++] }), j++
    else if (lcs[i + 1][j] >= lcs[i][j + 1]) out.push({ kind: 'del', text: a[i++] })
    else out.push({ kind: 'add', text: b[j++] })
  }
  while (i < a.length) out.push({ kind: 'del', text: a[i++] })
  while (j < b.length) out.push({ kind: 'add', text: b[j++] })
  return out
}
