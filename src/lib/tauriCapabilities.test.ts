import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
// @ts-expect-error plain JS tool, shared with the command line
import { appCommands, APPROVAL_ONLY, BARE_DENIED, capabilities } from '../../scripts/tauri-capabilities.mjs'

const dir = join(import.meta.dirname, '../../src-tauri/capabilities')
const committed = (name: string) => JSON.parse(readFileSync(join(dir, name), 'utf8')) as { windows: string[]; permissions: string[] }
const allow = (c: string) => `allow-${c.replace(/_/g, '-')}`

describe('what each window may call', () => {
  const made = capabilities() as Record<string, { permissions: string[] }>

  it('is what scripts/tauri-capabilities.mjs makes: run it again when a command or an import changes', () => {
    expect(committed('main.json')).toEqual(made['main.json'])
    expect(committed('bare.json')).toEqual(made['bare.json'])
    expect(committed('ai-approval.json')).toEqual(made['ai-approval.json'])
  })

  it('lets the main window call every command but the ones that answer an AI approval prompt', () => {
    const main = committed('main.json')
    expect(main.windows).toEqual(['main'])
    for (const c of appCommands() as string[]) {
      if ((APPROVAL_ONLY as string[]).includes(c)) expect(main.permissions, c).not.toContain(allow(c))
      else expect(main.permissions, c).toContain(allow(c))
    }
  })

  it('gives only the AI approval window the commands that read and answer approval prompts, and nothing else of the app', () => {
    expect(APPROVAL_ONLY).toEqual(['mcp_approval_pending', 'mcp_approval_answer'])
    const approval = committed('ai-approval.json')
    expect(approval.windows).toEqual(['ai-approval'])
    for (const c of APPROVAL_ONLY as string[]) expect(approval.permissions, c).toContain(allow(c))
    // Its own commands plus the language setting; no data, no timer, no plugins.
    expect(approval.permissions.filter((p) => p !== 'core:default').sort()).toEqual(['allow-mcp-approval-answer', 'allow-mcp-approval-pending', 'allow-settings-get'])
    for (const name of ['main.json', 'bare.json']) {
      for (const c of APPROVAL_ONLY as string[]) expect(committed(name).permissions, `${name} ${c}`).not.toContain(allow(c))
    }
  })

  it('keeps the small windows to what they need: no addon install, no organization API, no data export, no purchases', () => {
    const bare = committed('bare.json')
    expect(bare.windows.sort()).toEqual(['prompt', 'quickswitch'])
    for (const c of ['addon_install', 'addon_registry_install', 'addon_pick', 'addon_uninstall', 'org_request', 'account_sign_in', 'data_export_json', 'import_run', 'billing_checkout', 'sync_now', 'backup_open_dir', 'report_export_addon']) {
      expect(bare.permissions, c).not.toContain(allow(c))
    }
    // ... and still has what it does: the timer, the lists the quick switch shows, hiding itself.
    for (const c of ['timer_start', 'timer_stop', 'activity_list', 'project_list', 'quickswitch_hide', 'prompt_hide', 'away_resolve', 'prompt_state']) {
      expect(bare.permissions, c).toContain(allow(c))
    }
    // No plugin access (opening links) for the small windows.
    expect(bare.permissions.some((p) => p.startsWith('opener:'))).toBe(false)
  })

  it('keeps destructive catalog and settings commands out of the small windows (least privilege)', () => {
    const bare = committed('bare.json')
    expect(BARE_DENIED as string[]).toEqual(expect.arrayContaining(['activity_delete', 'project_delete', 'tag_delete', 'cost_center_delete', 'cost_center_save', 'settings_set']))
    for (const c of BARE_DENIED as string[]) expect(bare.permissions, c).not.toContain(allow(c))
    // The main window still has them.
    for (const c of BARE_DENIED as string[]) expect(committed('main.json').permissions, c).toContain(allow(c))
  })

  it('lets only the main window delete, create, regenerate or change the permissions of an AI integration, and read the global activity log', () => {
    for (const c of ['mcp_integration_delete', 'mcp_integration_regenerate', 'mcp_integration_create', 'mcp_integration_set_policy', 'mcp_integration_apply_preset', 'mcp_integration_reset_always_allow', 'mcp_audit_list', 'mcp_audit_count', 'mcp_audit_clients']) {
      expect(committed('main.json').permissions, c).toContain(allow(c))
      expect(committed('bare.json').permissions, c).not.toContain(allow(c))
      expect(committed('ai-approval.json').permissions, c).not.toContain(allow(c))
    }
  })

  it('has no window that is not described here', () => {
    expect(committed('main.json').windows.concat(committed('bare.json').windows, committed('ai-approval.json').windows).sort()).toEqual(['ai-approval', 'main', 'prompt', 'quickswitch'])
  })
})
