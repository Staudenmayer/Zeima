// What the AI integrations settings need that is not UI: the permission cascade, the setup text for each AI client
// and a line diff for the preview of a configuration file. No commands here, so it is safe to test and to import.

import type { Category, Decision, Perm, PolicyMatrix, PolicyPreset, Resource, ResourcePolicy } from '@/bindings'

// ------------------------------------------------------------------ permissions (mirrors zeima_mcp::category, docs/mcp-design.md 13.1)

export type PolicyKey = Category

export const ACTIONS: Category[] = ['read', 'write', 'delete']
export const DECISIONS: Decision[] = ['allow', 'ask', 'deny']
/** UI order = backend order (Resource::ALL). */
export const RESOURCES: Resource[] = ['context', 'timeEntries', 'timer', 'tasks', 'reports', 'projects', 'activities', 'tags', 'costCenters']
export const PRESETS: PolicyPreset[] = ['readOnly', 'timeTracking', 'fullWithApproval']
export const DEFAULT_PRESET: PolicyPreset = 'fullWithApproval'

export type ResourceGroup = 'time' | 'catalogue'
export const GROUPS: { group: ResourceGroup; resources: Resource[] }[] = [
  { group: 'time', resources: ['context', 'timeEntries', 'timer', 'tasks', 'reports'] },
  { group: 'catalogue', resources: ['projects', 'activities', 'tags', 'costCenters'] },
]

/** The actions a resource has; every other cell is "not applicable" and always deny. */
const HAS: Record<Resource, Category[]> = {
  context: ['read'],
  timeEntries: ['read', 'write', 'delete'],
  timer: ['read', 'write'],
  tasks: ['read', 'write', 'delete'],
  reports: ['read'],
  projects: ['read', 'write', 'delete'],
  activities: ['read', 'write', 'delete'],
  tags: ['read', 'write', 'delete'],
  costCenters: ['read', 'write', 'delete'],
}

export const isNa = (resource: Resource, action: Category): boolean => !HAS[resource].includes(action)

/** "Always allow" is only ever offered for time entries, the timer and tasks (never catalogue, never delete). */
export const alwaysAllowOffered = (resource: Resource): boolean => resource === 'timeEntries' || resource === 'timer' || resource === 'tasks'

/** Whose names the AI only sees when it may read them (read = allow). */
export const NAME_RESOURCES: Resource[] = ['projects', 'activities', 'tags', 'tasks']

const cell = (resource: Resource, read: Decision, write: Decision, delete_: Decision, alwaysAllowWrite = false): ResourcePolicy => ({
  resource,
  read,
  write,
  delete: delete_,
  alwaysAllowWrite,
})

/** The preset tables of 13.1, with the always-allow flags cleared. */
export function presetMatrix(preset: PolicyPreset): PolicyMatrix {
  const w: Decision = preset === 'readOnly' ? 'deny' : 'ask'
  const cat: Decision = preset === 'fullWithApproval' ? 'ask' : 'deny'
  return {
    cells: RESOURCES.map((r) => {
      const has = (a: Category) => !isNa(r, a)
      const catalogue = GROUPS[1].resources.includes(r)
      const wr: Decision = !has('write') ? 'deny' : catalogue ? cat : w
      const de: Decision = !has('delete') ? 'deny' : catalogue ? cat : w
      return cell(r, 'allow', wr, de)
    }),
  }
}

/** Which preset the matrix equals (always-allow flags ignored, a missing resource never matches), else null = custom. */
export function matchPreset(matrix: PolicyMatrix): PolicyPreset | null {
  return (
    PRESETS.find((p) => {
      const want = presetMatrix(p)
      return want.cells.every((w) => {
        const c = matrix.cells.find((x) => x.resource === w.resource)
        return !!c && c.read === w.read && (isNa(w.resource, 'write') || c.write === w.write) && (isNa(w.resource, 'delete') || c.delete === w.delete)
      })
    }) ?? null
  )
}

export function cellOf(matrix: PolicyMatrix, resource: Resource): ResourcePolicy {
  return matrix.cells.find((c) => c.resource === resource) ?? cell(resource, 'deny', 'deny', 'deny')
}

/** Write and delete are locked (shown as deny) while the row's read is deny. */
export function isCellLocked(matrix: PolicyMatrix, resource: Resource, action: Category): boolean {
  return action !== 'read' && !isNa(resource, action) && cellOf(matrix, resource).read === 'deny'
}

/**
 * Sets one decision of one resource. Read deny forces the rest of the row to deny; a write other than "ask" drops the
 * row's always-allow (it only turns a write "ask" into "allow"). Cells a resource lacks stay deny.
 */
export function withCell(matrix: PolicyMatrix, resource: Resource, action: Category, decision: Decision): PolicyMatrix {
  if (isNa(resource, action)) return matrix
  return {
    cells: matrix.cells.map((c) => {
      if (c.resource !== resource) return c
      const next = { ...c, [action]: decision }
      if (next.read === 'deny') return { ...next, write: 'deny', delete: 'deny', alwaysAllowWrite: false }
      if (next.write !== 'ask') next.alwaysAllowWrite = false
      return next
    }),
  }
}

const RANK: Record<Decision, number> = { deny: 0, ask: 1, allow: 2 }

export interface Loosened {
  resource: Resource
  action: Category
  from: Decision
  to: Decision
}

/** Every applicable cell that becomes more permissive (deny < ask < allow) going from one matrix to the other. */
export function loosened(from: PolicyMatrix, to: PolicyMatrix): Loosened[] {
  const out: Loosened[] = []
  for (const resource of RESOURCES)
    for (const action of ACTIONS) {
      if (isNa(resource, action)) continue
      const a = cellOf(from, resource)[action]
      const b = cellOf(to, resource)[action]
      if (RANK[b] > RANK[a]) out.push({ resource, action, from: a, to: b })
    }
  return out
}

/** A single cell change that needs a confirmation: write or delete set to allow (and not already allow). */
export function cellNeedsConfirm(matrix: PolicyMatrix, resource: Resource, action: Category, decision: Decision): boolean {
  return action !== 'read' && decision === 'allow' && !isNa(resource, action) && cellOf(matrix, resource)[action] !== 'allow'
}

/** The matrix with one resource's always-allow cleared (what the reset button shows while the command runs). */
export function withoutAlwaysAllow(matrix: PolicyMatrix, resource: Resource): PolicyMatrix {
  return { cells: matrix.cells.map((c) => (c.resource === resource ? { ...c, alwaysAllowWrite: false } : c)) }
}

export interface CellView {
  action: Category
  na: boolean
  locked: boolean
  /** What is shown: deny while locked, null when not applicable. */
  decision: Decision | null
}
export interface RowView {
  resource: Resource
  cells: CellView[]
  alwaysAllow: boolean
}
export interface GroupView {
  group: ResourceGroup
  rows: RowView[]
}

/** The data both layouts (table and stacked blocks) render. */
export function matrixView(matrix: PolicyMatrix): GroupView[] {
  return GROUPS.map(({ group, resources }) => ({
    group,
    rows: resources.map((resource) => {
      const c = cellOf(matrix, resource)
      return {
        resource,
        alwaysAllow: c.alwaysAllowWrite && alwaysAllowOffered(resource),
        cells: ACTIONS.map((action) => {
          const na = isNa(resource, action)
          const locked = isCellLocked(matrix, resource, action)
          return { action, na, locked, decision: na ? null : locked ? 'deny' : c[action] }
        }),
      }
    }),
  }))
}

/** The resources that carry an "always allow". */
export function alwaysAllowed(matrix: PolicyMatrix): Resource[] {
  return matrix.cells.filter((c) => c.alwaysAllowWrite && alwaysAllowOffered(c.resource)).map((c) => c.resource)
}

/**
 * An integration migrated from the old one-row settings with read = ask: the names of projects, activities, tags and
 * tasks are hidden from it even after approval (names show only for read = allow).
 */
export function hasHiddenNames(matrix: PolicyMatrix): boolean {
  return NAME_RESOURCES.some((r) => cellOf(matrix, r).read === 'ask')
}

/** The activity log badge: resource label key (null for old rows without one) and the action key. */
export function auditBadge(row: { resource: string | null; action: string | null; category: string }): { resource: Resource | null; action: Category } {
  const resource = RESOURCES.find((r) => r === row.resource) ?? null
  const action = ACTIONS.find((a) => a === row.action) ?? ACTIONS.find((a) => a === row.category) ?? 'read'
  return { resource, action }
}

/** Approval detail labels the backend sends in English, mapped to translation keys (others are shown as sent). */
const DETAIL_KEYS: Record<string, string> = {
  Shared: 'shared',
  'Also deletes': 'alsoDeletes',
  'Tasks on it': 'tasksOnIt',
  'Used on': 'usedOn',
  Usage: 'usage',
}
export const detailLabelKey = (label: string): string | null => DETAIL_KEYS[label] ?? null

/** `also` needs as (action, resource) pairs without duplicates, in the order sent. */
export function alsoNeeds(also: Perm[]): Perm[] {
  const seen = new Set<string>()
  return also.filter((p) => !seen.has(`${p.resource}/${p.action}`) && !!seen.add(`${p.resource}/${p.action}`))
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

/**
 * One shell word: left alone if it is plain, otherwise quoted. POSIX shells: single quotes (`'` becomes `'\''`).
 * Windows (PowerShell): single quotes too, with `'` doubled, because `$(...)`, `$var` and `%VAR%` expand inside double
 * quotes. A Windows word is bare only if it has no character PowerShell treats specially (comma, `@`, `%`, `^`, `$`).
 */
export function quote(word: string, os: Os): string {
  if (os === 'windows') {
    if (word !== '' && /^[A-Za-z0-9_+=:./\\-]+$/.test(word)) return word
    return `'${word.replace(/'/g, "''")}'`
  }
  if (word !== '' && /^[A-Za-z0-9_@%+=:,./-]+$/.test(word)) return word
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

/** The command that removes Zeima's entry from an AI client's own configuration, if the client has one. */
export function removeCommand(client: string): string | null {
  switch (client) {
    case 'claude_code':
      return 'claude mcp remove zeima'
    case 'codex':
      return 'codex mcp remove zeima'
    case 'gemini_cli':
      // `mcp add` above writes the user scope; `remove` defaults to the project scope.
      return 'gemini mcp remove -s user zeima'
    default:
      return null
  }
}

export interface UpdateStep {
  kind: 'command' | 'json'
  /** What adds the entry with the new token (a command, or the snippet that replaces the old entry). */
  text: string
  /** The command that removes the old entry first, for the CLIs that refuse a name that already exists. */
  remove: string | null
}

/**
 * What the person runs to move an existing AI client to a regenerated token. `claude mcp add` (and the other two CLIs)
 * refuse a name that already exists, so for them there are two separate commands, remove then add (no `&&`: Windows
 * PowerShell 5.1 does not parse it, and a missing entry must not block the add). The clients configured with a
 * snippet get the snippet (replace the old entry), as for a new client.
 */
export function updateCommand(client: ClientKind, l: Launch, os: Os): UpdateStep {
  const add = copyText(client, l, os)
  return { ...add, remove: add.kind === 'command' ? removeCommand(client) : null }
}

// ------------------------------------------------------------------ global activity log

export const ALL = 'all'
/** Outcomes the log filter offers (the ones the backend writes). */
export const OUTCOMES = ['allowed', 'approved', 'denied_policy', 'denied_revoked', 'denied_user', 'timeout', 'too_many', 'cancelled', 'error', 'folded'] as const

/** The select values (`all` = no filter) as the command arguments (`null` = no filter). */
export function auditFilterArgs(client: string, outcome: string): { integrationId: string | null; outcome: string | null } {
  return { integrationId: client === ALL ? null : client, outcome: outcome === ALL ? null : outcome }
}

/** The name a row shows: the name when the row was written; `fallback` for rows from before the name was stored. */
export function auditClientName(row: { integrationName: string }, fallback: string): string {
  return row.integrationName.trim() || fallback
}

/** One entry per client of the log for the filter select (the backend lists each id once, deleted ones included). */
export function auditClientOptions(clients: { integrationId: string; integrationName: string; integrationExists: boolean }[], fallback: string, deleted: string) {
  return clients.map((c) => ({ value: c.integrationId, label: `${c.integrationName.trim() || fallback}${c.integrationExists ? '' : ` (${deleted})`}` }))
}

/** Calls `fn` once, `ms` after the last call (trailing debounce); `cancel` drops a pending call. */
export function trailing(fn: () => void, ms: number): { (): void; cancel: () => void } {
  let timer: ReturnType<typeof setTimeout> | undefined
  const run = () => {
    clearTimeout(timer)
    timer = setTimeout(fn, ms)
  }
  run.cancel = () => clearTimeout(timer)
  return run
}
