import { createSSRApp } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { createI18n } from 'vue-i18n'
import { describe, expect, it, vi } from 'vitest'
import type { PolicyMatrix } from '@/bindings'
import en from '@/i18n/en'
import { presetMatrix, withCell } from '@/lib/mcpSetup'
import AiPolicyMatrix from './AiPolicyMatrix.vue'

vi.mock('@/components/ui/button', async () => {
  const { defineComponent, h } = await import('vue')
  return { Button: defineComponent({ inheritAttrs: true, setup: (_, { slots }) => () => h('button', slots.default?.()) }) }
})

// Same reason as the Button: lucide's icons are built on another copy of Vue than the server renderer here.
vi.mock('@lucide/vue', async () => {
  const { defineComponent, h } = await import('vue')
  const icon = defineComponent(() => () => h('svg'))
  return { Check: icon, CircleQuestionMark: icon, X: icon }
})

async function render(matrix: PolicyMatrix) {
  const app = createSSRApp(AiPolicyMatrix, { matrix })
  app.use(createI18n({ legacy: false, locale: 'en', messages: { en } }))
  return renderToString(app as never)
}
// The classes also say `disabled:`; only the attribute counts.
const DISABLED = /\sdisabled[\s>=]/
const cellTag = (html: string, id: string) => html.match(new RegExp(`<button[^>]*data-testid="${id}"[^>]*>`))?.[0] ?? ''

describe('policy matrix', () => {
  it('shows the preset buttons and no Custom for a preset', async () => {
    const html = await render(presetMatrix('timeTracking'))
    expect(html).toContain('Time tracking assistant')
    expect(html).not.toContain('data-testid="preset-custom"')
    expect(cellTag(html, 'preset-timeTracking')).toContain('aria-pressed="true"')
  })

  it('shows Custom when the matrix matches no preset', async () => {
    expect(await render(withCell(presetMatrix('readOnly'), 'tags', 'write', 'allow'))).toContain('data-testid="preset-custom"')
  })

  it('groups the rows, shows a dash for cells that do not apply and no control', async () => {
    const html = await render(presetMatrix('fullWithApproval'))
    expect(html).toContain('Time tracking')
    expect(html).toContain('Catalogue')
    expect(html).toContain('data-testid="na-context-write"')
    expect(html).toContain('data-testid="na-timer-delete"')
    expect(html).not.toContain('data-testid="cell-timer-delete-')
    expect(html).not.toContain('data-testid="cell-reports-write-')
  })

  it('disables write and delete of a row whose read is deny and explains why', async () => {
    const html = await render(withCell(presetMatrix('fullWithApproval'), 'projects', 'read', 'deny'))
    expect(cellTag(html, 'cell-projects-write-allow')).toMatch(DISABLED)
    expect(cellTag(html, 'cell-projects-delete-ask')).toMatch(DISABLED)
    expect(cellTag(html, 'cell-projects-read-allow')).not.toMatch(DISABLED)
    expect(cellTag(html, 'cell-tags-write-allow')).not.toMatch(DISABLED)
    expect(html).toContain('Reading is denied, so changing and deleting are denied too.')
  })

  it('shows the always-allowed chip only on the three resources', async () => {
    const m = presetMatrix('fullWithApproval')
    const flagged = { cells: m.cells.map((c) => ({ ...c, alwaysAllowWrite: true })) }
    const html = await render(flagged)
    for (const r of ['timeEntries', 'timer', 'tasks']) expect(html).toContain(`data-testid="reset-${r}"`)
    for (const r of ['projects', 'activities', 'tags', 'costCenters', 'context', 'reports']) expect(html).not.toContain(`data-testid="reset-${r}"`)
  })

  it('shows the hidden-names footnote always and the migration note for read = ask', async () => {
    const html = await render(presetMatrix('fullWithApproval'))
    expect(html).toContain('hidden from the AI')
    expect(html).not.toContain('migrated-names-note')
    expect(await render(withCell(presetMatrix('fullWithApproval'), 'tasks', 'read', 'ask'))).toContain('migrated-names-note')
  })
})
