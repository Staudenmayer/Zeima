import { createSSRApp } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { createI18n } from 'vue-i18n'
import { describe, expect, it, vi } from 'vitest'
import type { ApprovalRequest } from '@/bindings'
import en from '@/i18n/en'
import AiApprovalView from './AiApprovalView.vue'

// reka-ui's Primitive is built on another copy of Vue than the server renderer here; plain elements show the same markup.
vi.mock('@/components/ui/badge', async () => {
  const { defineComponent, h } = await import('vue')
  return { Badge: defineComponent((_, { slots }) => () => h('span', { class: 'badge' }, slots.default?.())) }
})
vi.mock('@/components/ui/button', async () => {
  const { defineComponent, h } = await import('vue')
  return { Button: defineComponent({ inheritAttrs: true, setup: (_, { slots }) => () => h('button', slots.default?.()) }) }
})

const request = (over: Partial<ApprovalRequest> = {}): ApprovalRequest => ({
  id: 'r1',
  integrationId: 'i1',
  integrationName: 'Claude Code',
  client: 'claude_code',
  tool: 'entry_create',
  category: 'write',
  resource: 'timeEntries',
  also: [],
  workspaceName: 'Personal',
  summary: 'Add entry <img src=x onerror=alert(1)>',
  details: [{ label: 'Note', value: '<b>bold</b> & more' }],
  alwaysAllowOffered: true,
  expiresAt: 0,
  ...over,
})

async function render(r: ApprovalRequest, extra: { waiting?: number; armed?: boolean; seconds?: number } = {}) {
  const i18n = createI18n({ legacy: false, locale: 'en', messages: { en } })
  const app = createSSRApp(AiApprovalView, { request: r, waiting: 0, seconds: 90, armed: true, ...extra })
  app.use(i18n)
  return renderToString(app as never) // two copies of Vue in node_modules: same runtime shape, different types
}

describe('approval view', () => {
  it('shows name, workspace, category, summary and details as escaped text', async () => {
    const html = await render(request())
    expect(html).toContain('Claude Code')
    expect(html).toContain('Personal')
    expect(html).toContain('Change')
    expect(html).toContain('Add entry &lt;img src=x onerror=alert(1)&gt;')
    expect(html).toContain('&lt;b&gt;bold&lt;/b&gt; &amp; more')
    expect(html).not.toContain('<img')
    expect(html).not.toContain('<b>')
  })

  it('shows the countdown and the queue', async () => {
    const html = await render(request(), { waiting: 2, seconds: 42 })
    expect(html).toContain('Answer within 42 s')
    expect(html).toContain('2 more waiting')
    expect(await render(request())).not.toContain('more waiting')
  })

  it('disables approving, but not denying, during the arming period', async () => {
    const html = await render(request(), { armed: false })
    for (const id of ['allow', 'always']) expect(html).toMatch(new RegExp(`data-testid="${id}"[^>]*disabled|disabled[^>]*data-testid="${id}"`))
    expect(html).not.toMatch(/data-testid="deny"[^>]*disabled|disabled[^>]*data-testid="deny"/)
    const armed = await render(request())
    expect(armed).not.toMatch(/disabled/)
  })

  it('offers "always allow" for writes only', async () => {
    expect(await render(request())).toContain('data-testid="always"')
    expect(await render(request({ alwaysAllowOffered: false }))).not.toContain('data-testid="always"')
    expect(await render(request({ category: 'delete', alwaysAllowOffered: true }))).not.toContain('data-testid="always"')
  })

  it('shows the resource and what the call also needs', async () => {
    const html = await render(request({ resource: 'projects', category: 'delete', also: [{ resource: 'tags', action: 'delete' }, { resource: 'tags', action: 'read' }] }))
    expect(html).toContain('data-testid="resource"')
    expect(html).toContain('Projects')
    expect(html).toContain('This also needs:')
    expect(html).toContain('delete tags, read tags')
    expect(await render(request())).not.toContain('data-testid="also"')
  })

  it('translates the catalogue detail labels and keeps the backend values', async () => {
    const html = await render(
      request({ details: [{ label: 'Also deletes', value: '2 project tags' }, { label: 'Used on', value: '5 entries' }, { label: 'Note', value: 'x' }] }),
    )
    expect(html).toContain('Also deletes:')
    expect(html).toContain('2 project tags')
    expect(html).toContain('Used on:')
  })
})
