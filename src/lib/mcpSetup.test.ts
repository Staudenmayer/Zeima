import { describe, expect, it, vi } from 'vitest'
import type { PolicyMatrix, Resource } from '@/bindings'
import de from '@/i18n/de'
import en from '@/i18n/en'
import {
  claudeCodeCommand,
  codexCommand,
  copyText,
  geminiCommand,
  alwaysAllowed,
  isCellLocked,
  isNa,
  loosened,
  cellNeedsConfirm,
  matchPreset,
  matrixView,
  presetMatrix,
  withCell,
  withoutAlwaysAllow,
  hasHiddenNames,
  auditBadge,
  alsoNeeds,
  detailLabelKey,
  RESOURCES,
  PRESETS,
  lineDiff,
  maskToken,
  mcpServersJson,
  osOf,
  quote,
  removeCommand,
  updateCommand,
  trailing,
  auditFilterArgs,
  auditClientName,
  auditClientOptions,
  vscodeJson,
  type Launch,
} from './mcpSetup'

const launch = (executable: string, endpoint = '/run/user/1000/zeima.sock'): Launch => ({ executable, endpoint, token: 'tok_abc-123' })

const matrix = (over: Partial<Record<Resource, Partial<PolicyMatrix['cells'][number]>>> = {}): PolicyMatrix => {
  const base = presetMatrix('fullWithApproval')
  return { cells: base.cells.map((c) => ({ ...c, ...over[c.resource] })) }
}
const of = (m: PolicyMatrix, r: Resource) => m.cells.find((c) => c.resource === r)!

describe('presets', () => {
  it('matches each preset and nothing else', () => {
    for (const p of PRESETS) expect(matchPreset(presetMatrix(p))).toBe(p)
    expect(matchPreset(matrix({ tags: { write: 'allow' } }))).toBeNull()
    expect(matchPreset(matrix({ context: { read: 'ask' } }))).toBeNull()
    expect(matchPreset({ cells: [] })).toBeNull()
  })
  it('ignores always-allow flags and the cells a resource lacks', () => {
    expect(matchPreset(matrix({ timer: { alwaysAllowWrite: true, delete: 'allow' } }))).toBe('fullWithApproval')
  })
  it('follows the tables of the design', () => {
    const ro = presetMatrix('readOnly')
    expect(of(ro, 'tasks')).toMatchObject({ read: 'allow', write: 'deny', delete: 'deny' })
    const tt = presetMatrix('timeTracking')
    expect(of(tt, 'timeEntries')).toMatchObject({ write: 'ask', delete: 'ask' })
    expect(of(tt, 'projects')).toMatchObject({ read: 'allow', write: 'deny', delete: 'deny' })
    expect(of(tt, 'reports')).toMatchObject({ write: 'deny', delete: 'deny' })
    expect(of(presetMatrix('fullWithApproval'), 'costCenters')).toMatchObject({ write: 'ask', delete: 'ask' })
    expect(presetMatrix('readOnly').cells.map((c) => c.resource)).toEqual(RESOURCES)
  })
  it('Custom (null) once a cell is changed from a preset', () => {
    expect(matchPreset(withCell(presetMatrix('readOnly'), 'projects', 'write', 'ask'))).toBeNull()
  })
})

describe('loosening confirmation', () => {
  it('lists what a preset makes looser', () => {
    const d = loosened(presetMatrix('readOnly'), presetMatrix('fullWithApproval'))
    expect(d).toContainEqual({ resource: 'projects', action: 'delete', from: 'deny', to: 'ask' })
    expect(d.some((x) => x.resource === 'timer' && x.action === 'delete')).toBe(false)
    expect(d).toHaveLength(13) // entries and tasks write+delete, timer write, 4 catalogue rows write+delete
    expect(d.every((x) => x.action !== 'read')).toBe(true)
  })
  it('is empty when a preset only tightens', () => {
    expect(loosened(presetMatrix('fullWithApproval'), presetMatrix('readOnly'))).toEqual([])
    expect(loosened(presetMatrix('timeTracking'), presetMatrix('timeTracking'))).toEqual([])
  })
  it('lists only the loosened cells of a mixed change', () => {
    const from = withCell(withCell(presetMatrix('timeTracking'), 'tags', 'write', 'allow'), 'tasks', 'read', 'ask')
    const d = loosened(from, presetMatrix('fullWithApproval'))
    expect(d).toContainEqual({ resource: 'tasks', action: 'read', from: 'ask', to: 'allow' })
    expect(d).toContainEqual({ resource: 'projects', action: 'write', from: 'deny', to: 'ask' })
    expect(d.some((x) => x.resource === 'tags' && x.action === 'write')).toBe(false) // allow -> ask tightens
  })
  it('a single cell asks only for write or delete set to allow', () => {
    const m = presetMatrix('fullWithApproval')
    expect(cellNeedsConfirm(m, 'projects', 'delete', 'allow')).toBe(true)
    expect(cellNeedsConfirm(m, 'tasks', 'write', 'allow')).toBe(true)
    expect(cellNeedsConfirm(m, 'tasks', 'read', 'allow')).toBe(false)
    expect(cellNeedsConfirm(m, 'tasks', 'write', 'ask')).toBe(false)
    expect(cellNeedsConfirm(m, 'tasks', 'write', 'deny')).toBe(false)
    expect(cellNeedsConfirm(withCell(m, 'tasks', 'write', 'allow'), 'tasks', 'write', 'allow')).toBe(false)
    expect(cellNeedsConfirm(m, 'timer', 'delete', 'allow')).toBe(false)
  })
})

describe('policy cascade', () => {
  it('read deny forces write and delete of that row to deny and drops always-allow', () => {
    const m = withCell(matrix({ tasks: { alwaysAllowWrite: true } }), 'tasks', 'read', 'deny')
    expect(of(m, 'tasks')).toEqual({ resource: 'tasks', read: 'deny', write: 'deny', delete: 'deny', alwaysAllowWrite: false })
    expect(of(m, 'projects').write).toBe('ask')
  })
  it('locks write and delete while read is deny, never read', () => {
    const m = withCell(matrix(), 'tags', 'read', 'deny')
    expect(isCellLocked(m, 'tags', 'write')).toBe(true)
    expect(isCellLocked(m, 'tags', 'delete')).toBe(true)
    expect(isCellLocked(m, 'tags', 'read')).toBe(false)
    expect(isCellLocked(m, 'projects', 'write')).toBe(false)
    expect(isCellLocked(m, 'timer', 'delete')).toBe(false) // not applicable is not "locked"
  })
  it('re-enabling read keeps the row denied until changed', () => {
    const m = withCell(withCell(matrix(), 'tags', 'read', 'deny'), 'tags', 'read', 'ask')
    expect(of(m, 'tags')).toMatchObject({ read: 'ask', write: 'deny', delete: 'deny' })
  })
  it('a write other than ask drops the always-allow', () => {
    expect(of(withCell(matrix({ timer: { alwaysAllowWrite: true } }), 'timer', 'write', 'allow'), 'timer').alwaysAllowWrite).toBe(false)
    expect(of(withCell(matrix({ timer: { alwaysAllowWrite: true } }), 'timer', 'read', 'ask'), 'timer').alwaysAllowWrite).toBe(true)
  })
})

describe('cells that do not apply', () => {
  it('context and reports are read only, the timer has no delete', () => {
    expect(isNa('context', 'write')).toBe(true)
    expect(isNa('reports', 'delete')).toBe(true)
    expect(isNa('timer', 'delete')).toBe(true)
    expect(isNa('timer', 'write')).toBe(false)
    expect(isNa('tags', 'delete')).toBe(false)
  })
  it('are never changed by withCell and show no decision', () => {
    const m = matrix()
    expect(withCell(m, 'timer', 'delete', 'allow')).toBe(m)
    const rows = matrixView(m).flatMap((g) => g.rows)
    expect(rows.find((r) => r.resource === 'context')!.cells.map((c) => c.na)).toEqual([false, true, true])
    expect(rows.find((r) => r.resource === 'timer')!.cells[2]).toMatchObject({ na: true, decision: null })
  })
})

describe('matrix view (both layouts render this)', () => {
  it('groups the nine resources as time tracking and catalogue, in order', () => {
    const v = matrixView(matrix())
    expect(v.map((g) => g.group)).toEqual(['time', 'catalogue'])
    expect(v[0].rows.map((r) => r.resource)).toEqual(['context', 'timeEntries', 'timer', 'tasks', 'reports'])
    expect(v[1].rows.map((r) => r.resource)).toEqual(['projects', 'activities', 'tags', 'costCenters'])
  })
  it('shows deny for locked cells', () => {
    const row = matrixView(withCell(matrix(), 'projects', 'read', 'deny'))[1].rows[0]
    expect(row.cells.map((c) => [c.locked, c.decision])).toEqual([[false, 'deny'], [true, 'deny'], [true, 'deny']])
  })
  it('offers always-allow only for time entries, the timer and tasks', () => {
    const all = RESOURCES.reduce((o, r) => ({ ...o, [r]: { alwaysAllowWrite: true } }), {})
    const rows = matrixView(matrix(all)).flatMap((g) => g.rows)
    expect(rows.filter((r) => r.alwaysAllow).map((r) => r.resource)).toEqual(['timeEntries', 'timer', 'tasks'])
    expect(alwaysAllowed(matrix(all))).toEqual(['timeEntries', 'timer', 'tasks'])
    expect(alwaysAllowed(withoutAlwaysAllow(matrix(all), 'timer'))).toEqual(['timeEntries', 'tasks'])
  })
})

describe('names hidden after migration', () => {
  it('flags read = ask on projects, activities, tags or tasks only', () => {
    expect(hasHiddenNames(matrix())).toBe(false)
    expect(hasHiddenNames(matrix({ tags: { read: 'ask' } }))).toBe(true)
    expect(hasHiddenNames(matrix({ timeEntries: { read: 'ask' }, costCenters: { read: 'ask' } }))).toBe(false)
  })
})

describe('activity log and approval helpers', () => {
  it('badges know all nine resources in both languages', () => {
    for (const r of RESOURCES) {
      expect(auditBadge({ resource: r, action: 'write', category: 'write' })).toEqual({ resource: r, action: 'write' })
      expect(en.settings.ai.resources[r]).toBeTruthy()
      expect(de.settings.ai.resources[r]).toBeTruthy()
    }
  })
  it('falls back to the category for old rows without a resource', () => {
    expect(auditBadge({ resource: null, action: null, category: 'delete' })).toEqual({ resource: null, action: 'delete' })
    expect(auditBadge({ resource: 'bogus', action: 'x', category: 'write' })).toEqual({ resource: null, action: 'write' })
  })
  it('translates the known catalogue detail labels, leaves others', () => {
    expect(['Shared', 'Also deletes', 'Tasks on it', 'Used on', 'Usage'].map(detailLabelKey)).toEqual(['shared', 'alsoDeletes', 'tasksOnIt', 'usedOn', 'usage'])
    expect(detailLabelKey('Note')).toBeNull()
  })
  it('lists also-needs once each', () => {
    const p = { resource: 'tags', action: 'delete' } as const
    expect(alsoNeeds([p, p, { resource: 'tags', action: 'read' }])).toHaveLength(2)
  })
})

describe('quoting', () => {
  it('leaves plain words alone', () => {
    expect(quote('/usr/bin/zeima', 'unix')).toBe('/usr/bin/zeima')
    expect(quote('ZEIMA_MCP_TOKEN=abc', 'unix')).toBe('ZEIMA_MCP_TOKEN=abc')
    expect(quote('C:\\Zeima\\zeima.exe', 'windows')).toBe('C:\\Zeima\\zeima.exe')
  })
  it('single-quotes for POSIX shells, escaping quotes', () => {
    expect(quote('/home/a b/Zeima.AppImage', 'unix')).toBe(`'/home/a b/Zeima.AppImage'`)
    expect(quote(`/home/o'neil/z`, 'unix')).toBe(`'/home/o'\\''neil/z'`)
    expect(quote('/Applications/Zeima Time.app/Contents/MacOS/zeima', 'unix')).toBe(`'/Applications/Zeima Time.app/Contents/MacOS/zeima'`)
    expect(quote('', 'unix')).toBe("''")
  })
  it('single-quotes for Windows (PowerShell)', () => {
    expect(quote('C:\\Program Files\\Zeima\\zeima.exe', 'windows')).toBe("'C:\\Program Files\\Zeima\\zeima.exe'")
    expect(quote('a"b c', 'windows')).toBe(`'a"b c'`)
    expect(quote('\\\\.\\pipe\\zeima & co', 'windows')).toBe("'\\\\.\\pipe\\zeima & co'")
  })
  it('guesses the OS from the user agent', () => {
    expect(osOf('Mozilla/5.0 (Windows NT 10.0; Win64; x64)')).toBe('windows')
    expect(osOf('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)')).toBe('unix')
    expect(osOf('Mozilla/5.0 (X11; Linux x86_64)')).toBe('unix')
  })
})

describe('setup text', () => {
  it('Claude Code: name before -e, token in -e, command after --', () => {
    const cmd = claudeCodeCommand(launch('/opt/Zeima App/zeima'), 'unix')
    expect(cmd).toBe(
      `claude mcp add --scope user --transport stdio zeima -e ZEIMA_MCP_TOKEN=tok_abc-123 -- '/opt/Zeima App/zeima' --mcp-stdio --endpoint /run/user/1000/zeima.sock`,
    )
    expect(cmd.indexOf(' zeima ')).toBeLessThan(cmd.indexOf(' -e '))
  })
  it('Claude Code on Windows quotes the executable', () => {
    expect(claudeCodeCommand(launch('C:\\Program Files\\Zeima\\zeima.exe', '\\\\.\\pipe\\zeima'), 'windows')).toBe(
      'claude mcp add --scope user --transport stdio zeima -e ZEIMA_MCP_TOKEN=tok_abc-123 -- \'C:\\Program Files\\Zeima\\zeima.exe\' --mcp-stdio --endpoint \\\\.\\pipe\\zeima',
    )
  })
  it('Codex and Gemini', () => {
    expect(codexCommand(launch('/z'), 'unix')).toBe('codex mcp add zeima --env ZEIMA_MCP_TOKEN=tok_abc-123 -- /z --mcp-stdio --endpoint /run/user/1000/zeima.sock')
    expect(geminiCommand(launch('/z y/z'), 'unix')).toBe(
      `gemini mcp add -s user -e ZEIMA_MCP_TOKEN=tok_abc-123 zeima '/z y/z' --mcp-stdio --endpoint /run/user/1000/zeima.sock`,
    )
  })
  it('a token with shell characters is quoted', () => {
    const l = { ...launch('/z'), token: "a b'c" }
    expect(codexCommand(l, 'unix')).toContain(`'ZEIMA_MCP_TOKEN=a b'\\''c'`)
  })
  it('mcpServers JSON has the token inline and parses back', () => {
    const json = JSON.parse(mcpServersJson(launch('C:\\Program Files\\z.exe')))
    expect(json.mcpServers.zeima).toEqual({
      command: 'C:\\Program Files\\z.exe',
      args: ['--mcp-stdio', '--endpoint', '/run/user/1000/zeima.sock'],
      env: { ZEIMA_MCP_TOKEN: 'tok_abc-123' },
    })
  })
  it('VS Code JSON asks for the token and never contains it', () => {
    const text = vscodeJson(launch('/z'))
    expect(text).not.toContain('tok_abc')
    const json = JSON.parse(text)
    expect(json.servers.zeima.type).toBe('stdio')
    expect(json.servers.zeima.env.ZEIMA_MCP_TOKEN).toBe('${input:zeima-token}')
    expect(json.inputs[0]).toMatchObject({ type: 'promptString', id: 'zeima-token', password: true })
  })
  it('picks the right text per client', () => {
    expect(copyText('cursor', launch('/z'), 'unix').kind).toBe('json')
    expect(copyText('claude_code', launch('/z'), 'unix').text.startsWith('claude mcp add')).toBe(true)
    expect(copyText('vscode', launch('/z'), 'unix').text).toContain('servers')
  })
  it('masks the token on screen', () => {
    expect(maskToken('a tok_abc-123 b tok_abc-123', 'tok_abc-123')).toBe('a •••••••• b ••••••••')
    expect(maskToken('x', '')).toBe('x')
  })
})

describe('line diff', () => {
  it('marks added and removed lines', () => {
    expect(lineDiff('a\nb\nc\n', 'a\nc\nd\n')).toEqual([
      { kind: 'same', text: 'a' },
      { kind: 'del', text: 'b' },
      { kind: 'same', text: 'c' },
      { kind: 'add', text: 'd' },
    ])
  })
  it('a new file is all additions', () => {
    expect(lineDiff('', '{}\n')).toEqual([{ kind: 'add', text: '{}' }])
  })
})

describe('removeCommand', () => {
  it('names the command that removes the entry for the clients that have one', () => {
    expect(removeCommand('claude_code')).toBe('claude mcp remove zeima')
    expect(removeCommand('codex')).toBe('codex mcp remove zeima')
    expect(removeCommand('gemini_cli')).toBe('gemini mcp remove -s user zeima')
    expect(removeCommand('cursor')).toBeNull()
  })
})

describe('updateCommand (regenerate)', () => {
  const l = launch('/usr/bin/zeima')
  it('gives the remove and the add as two separate commands, never joined by &&', () => {
    const claude = updateCommand('claude_code', l, 'unix')
    expect(claude.remove).toBe('claude mcp remove zeima')
    expect(claude.text).toBe(claudeCodeCommand(l, 'unix'))
    expect(claude.text).toContain('ZEIMA_MCP_TOKEN=tok_abc-123')
    expect(updateCommand('codex', l, 'unix')).toMatchObject({ remove: 'codex mcp remove zeima', text: codexCommand(l, 'unix') })
    expect(updateCommand('gemini_cli', l, 'unix')).toMatchObject({ remove: 'gemini mcp remove -s user zeima', text: geminiCommand(l, 'unix') })
    for (const os of ['unix', 'windows'] as const)
      for (const k of ['claude_code', 'codex', 'gemini_cli'] as const) {
        const u = updateCommand(k, l, os)
        expect(u.text).not.toContain('&&')
        expect(u.remove).not.toContain('&&')
      }
  })
  it('gives the snippet for the clients configured with one', () => {
    expect(updateCommand('claude_desktop', l, 'unix')).toEqual({ ...copyText('claude_desktop', l, 'unix'), remove: null })
    expect(updateCommand('vscode', l, 'unix')).toMatchObject({ kind: 'json', text: vscodeJson(l), remove: null })
    expect(updateCommand('cursor', l, 'unix').text).toBe(mcpServersJson(l))
    expect(updateCommand('custom', l, 'unix').text).toBe(mcpServersJson(l))
  })
})

describe('quote for PowerShell and POSIX', () => {
  it('quotes Windows words with single quotes so nothing expands', () => {
    expect(quote('C:\\Program Files\\Zeima\\zeima.exe', 'windows')).toBe("'C:\\Program Files\\Zeima\\zeima.exe'")
    expect(quote('$(calc)', 'windows')).toBe("'$(calc)'")
    expect(quote('%APPDATA%\\x', 'windows')).toBe("'%APPDATA%\\x'")
    expect(quote("it's", 'windows')).toBe("'it''s'")
    expect(quote('a,b', 'windows')).toBe("'a,b'")
    expect(quote('C:\\Zeima\\zeima.exe', 'windows')).toBe('C:\\Zeima\\zeima.exe')
    expect(quote('', 'windows')).toBe("''")
  })
  it('keeps the POSIX quoting', () => {
    expect(quote('/opt/Zeima App/zeima', 'unix')).toBe("'/opt/Zeima App/zeima'")
    expect(quote('$(x)', 'unix')).toBe("'$(x)'")
    expect(quote('%X%', 'unix')).toBe('%X%')
    expect(quote("it's", 'unix')).toBe("'it'\\''s'")
    expect(quote('/usr/bin/zeima', 'unix')).toBe('/usr/bin/zeima')
  })
  it('puts a Windows path with spaces, $(x), %X% and a quote through the whole command safely', () => {
    const w = claudeCodeCommand(launch("C:\\Program Files\\Z'x\\$(x)\\%X%.exe"), 'windows')
    expect(w).toContain("'C:\\Program Files\\Z''x\\$(x)\\%X%.exe'")
    expect(w).not.toContain('"')
  })
})

describe('global activity log helpers', () => {
  it('maps the select values to command arguments', () => {
    expect(auditFilterArgs('all', 'all')).toEqual({ integrationId: null, outcome: null })
    expect(auditFilterArgs('i1', 'denied_user')).toEqual({ integrationId: 'i1', outcome: 'denied_user' })
  })
  it('shows the stored name, with a fallback for rows without one', () => {
    expect(auditClientName({ integrationName: ' Work ' }, '?')).toBe('Work')
    expect(auditClientName({ integrationName: '' }, 'Unknown client')).toBe('Unknown client')
  })
  it('marks deleted clients in the filter options', () => {
    const opts = auditClientOptions(
      [
        { integrationId: 'a', integrationName: 'Work', integrationExists: true },
        { integrationId: 'b', integrationName: 'Old', integrationExists: false },
      ],
      '?',
      'deleted',
    )
    expect(opts).toEqual([
      { value: 'a', label: 'Work' },
      { value: 'b', label: 'Old (deleted)' },
    ])
  })
})

describe('trailing', () => {
  it('runs once, a second after the last of a burst', () => {
    vi.useFakeTimers()
    const fn = vi.fn()
    const t = trailing(fn, 1000)
    for (let i = 0; i < 20; i++) {
      t()
      vi.advanceTimersByTime(100)
    }
    expect(fn).not.toHaveBeenCalled()
    vi.advanceTimersByTime(1000)
    expect(fn).toHaveBeenCalledTimes(1)
    t()
    t.cancel()
    vi.advanceTimersByTime(2000)
    expect(fn).toHaveBeenCalledTimes(1)
    vi.useRealTimers()
  })
})
