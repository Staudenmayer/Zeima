import { describe, expect, it } from 'vitest'
import {
  claudeCodeCommand,
  codexCommand,
  copyText,
  geminiCommand,
  isLocked,
  lineDiff,
  maskToken,
  mcpServersJson,
  osOf,
  quote,
  vscodeJson,
  withDecision,
  type Launch,
} from './mcpSetup'

const launch = (executable: string, endpoint = '/run/user/1000/zeima.sock'): Launch => ({ executable, endpoint, token: 'tok_abc-123' })

describe('policy cascade', () => {
  const base = { read: 'allow', write: 'ask', delete: 'ask' } as const
  it('read deny forces write and delete to deny', () => {
    expect(withDecision(base, 'read', 'deny')).toEqual({ read: 'deny', write: 'deny', delete: 'deny' })
  })
  it('locks write and delete while read is deny, never read', () => {
    const denied = withDecision(base, 'read', 'deny')
    expect(isLocked(denied, 'write')).toBe(true)
    expect(isLocked(denied, 'delete')).toBe(true)
    expect(isLocked(denied, 'read')).toBe(false)
    expect(isLocked(base, 'write')).toBe(false)
  })
  it('keeps the other decisions when read is not deny', () => {
    expect(withDecision(base, 'write', 'allow')).toEqual({ read: 'allow', write: 'allow', delete: 'ask' })
    expect(withDecision({ read: 'deny', write: 'deny', delete: 'deny' }, 'read', 'ask')).toEqual({ read: 'ask', write: 'deny', delete: 'deny' })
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
  it('double-quotes for Windows', () => {
    expect(quote('C:\\Program Files\\Zeima\\zeima.exe', 'windows')).toBe('"C:\\Program Files\\Zeima\\zeima.exe"')
    expect(quote('a"b c', 'windows')).toBe('"a\\"b c"')
    expect(quote('\\\\.\\pipe\\zeima & co', 'windows')).toBe('"\\\\.\\pipe\\zeima & co"')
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
      'claude mcp add --scope user --transport stdio zeima -e ZEIMA_MCP_TOKEN=tok_abc-123 -- "C:\\Program Files\\Zeima\\zeima.exe" --mcp-stdio --endpoint \\\\.\\pipe\\zeima',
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
