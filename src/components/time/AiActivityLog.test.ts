import { createSSRApp } from 'vue'
import { renderToString } from 'vue/server-renderer'
import { createI18n } from 'vue-i18n'
import { describe, expect, it, vi } from 'vitest'
import en from '@/i18n/en'
import de from '@/i18n/de'
import AiActivityLog from './AiActivityLog.vue'

// Server rendering does not run onMounted: this is the log before anything loads (empty, collapsed).
vi.mock('@/bindings', () => ({
  commands: {},
  events: { mcpActivity: { listen: () => Promise.resolve(() => {}) } },
}))
vi.mock('@lucide/vue', async () => {
  const { defineComponent, h } = await import('vue')
  return { ChevronRight: defineComponent(() => () => h('svg')) }
})
vi.mock('@/composables/useFormat', () => ({ useFormat: () => ({ shortDate: () => '', time: () => '' }) }))
vi.mock('@/composables/useBreakpoint', () => ({ useBreakpoint: () => ({ isPhone: false }) }))
vi.mock('@/components/ui/badge', async () => {
  const { defineComponent, h } = await import('vue')
  return { Badge: defineComponent((_, { slots }) => () => h('span', slots.default?.())) }
})
vi.mock('@/components/ui/button', async () => {
  const { defineComponent, h } = await import('vue')
  return { Button: defineComponent((_, { slots }) => () => h('button', slots.default?.())) }
})
vi.mock('@/components/ui/select', async () => {
  const { defineComponent, h } = await import('vue')
  const box = (tag: string) => defineComponent({ inheritAttrs: true, setup: (_, { slots }) => () => h(tag, slots.default?.()) })
  return { Select: box('div'), SelectContent: box('div'), SelectItem: box('div'), SelectTrigger: box('button'), SelectValue: box('span') }
})

async function render(locale: 'en' | 'de' = 'en') {
  const i18n = createI18n({ legacy: false, locale, messages: { en, de } })
  const app = createSSRApp(AiActivityLog)
  app.use(i18n)
  return renderToString(app as never)
}

describe('AiActivityLog', () => {
  it('is one global box with the always-visible total, a disabled toggle while empty, and both filters', async () => {
    const html = await render()
    expect(html).toContain('AI activity')
    expect(html).toContain('No activity yet')
    expect(html).toMatch(/data-testid="audit-toggle"[^>]*disabled|disabled[^>]*data-testid="audit-toggle"/)
    expect(html).toContain('data-testid="audit-client"')
    expect(html).toContain('data-testid="audit-outcome"')
    expect(html).not.toContain('data-testid="audit-log"')
  })
  it('has the plural forms in both languages', () => {
    for (const m of [en, de]) {
      const forms = m.settings.ai.activityCount.split('|').map((s: string) => s.trim())
      expect(forms).toHaveLength(3)
      expect(forms[2]).toContain('{n}')
    }
    expect(en.settings.ai.deletedClient).toBe('deleted')
  })
})
