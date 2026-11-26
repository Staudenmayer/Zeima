<script setup lang="ts">
import { computed, watchEffect } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { docPage, isDocSlug } from '../data/docPages'
import { docSections } from '../data/docs'
import NotFoundView from './NotFoundView.vue'

const route = useRoute()
const router = useRouter()

const slug = computed(() => {
  const s = String(route.params.slug ?? '')
  return isDocSlug(s) ? s : null
})
const page = computed(() => (slug.value ? docPage(slug.value) : null))
const toc = computed(() => page.value?.headings.filter((h) => h.level === 2) ?? [])
const section = computed(() => docSections.find((s) => s.docs.some((d) => d.to === `/docs/${slug.value}`)))
const related = computed(() => section.value?.docs.filter((d) => d.to !== `/docs/${slug.value}`) ?? [])

// After the router has set the generic title.
watchEffect(() => { if (page.value) document.title = `${page.value.title} | Zeima` }, { flush: 'post' })

/** Links inside the rendered text navigate without reloading the site. */
function onClick(event: MouseEvent) {
  if (event.defaultPrevented || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
  const href = (event.target as Element).closest('a')?.getAttribute('href')
  if (!href?.startsWith('/')) return
  event.preventDefault()
  void router.push(href)
}
</script>

<template>
  <NotFoundView v-if="!page" />
  <main v-else class="z-wrap doc-main">
    <nav aria-label="On this page" class="doc-side">
      <router-link to="/docs" class="z-link" style="text-decoration:none;color:var(--mut);margin-bottom:12px">← Documentation</router-link>
      <template v-if="toc.length">
        <span class="z-label-up" style="margin-bottom:8px">On this page</span>
        <router-link v-for="h in toc" :key="h.id" :to="{ path: route.path, hash: '#' + h.id }" class="z-link" style="text-decoration:none;padding:4px 0">{{ h.text }}</router-link>
      </template>
    </nav>

    <div class="doc-body">
      <header style="display:flex;flex-direction:column;gap:12px">
        <span v-if="section" class="z-eyebrow">{{ section.title }}</span>
        <h1 class="doc-title">{{ page.title }}</h1>
      </header>
      <!-- Our own markdown, rendered with raw HTML disabled. -->
      <article class="md" @click="onClick" v-html="page.html"></article>
      <nav v-if="related.length" aria-label="Related pages" class="doc-related">
        <span class="z-label-up">More in {{ section?.title }}</span>
        <router-link v-for="d in related" :key="d.title" :to="d.to" class="z-inline-link">{{ d.title }} →</router-link>
      </nav>
    </div>
  </main>
</template>

<style scoped>
.doc-main { padding-top: 56px; padding-bottom: 120px; display: flex; gap: 72px; align-items: flex-start; }
.doc-side { flex: 0 0 240px; position: sticky; top: 108px; max-height: calc(100vh - 132px); overflow-y: auto; display: flex; flex-direction: column; font-size: 14px; line-height: 22px; }
.doc-body { flex: 1 1 0; min-width: 0; max-width: 820px; display: flex; flex-direction: column; gap: 32px; }
.doc-title { margin: 0; font-size: clamp(32px,4.4vw,48px); line-height: 1.08; font-weight: 600; letter-spacing: -0.03em; text-wrap: balance; }
.doc-related { display: flex; flex-direction: column; gap: 8px; padding-top: 32px; border-top: 1px solid var(--bd); }
@media (max-width: 900px) { .doc-main { flex-direction: column; gap: 32px; padding-top: 32px; padding-bottom: 72px; } .doc-side { flex: none; position: static; max-height: none; } .doc-body { flex: none; width: 100%; } }

.md { overflow-wrap: break-word; }
.md :deep(> :first-child) { margin-top: 0; }
.md :deep(h2) { font-size: 26px; line-height: 32px; font-weight: 600; letter-spacing: -0.02em; margin: 48px 0 16px; }
.md :deep(h3) { font-size: 20px; line-height: 28px; font-weight: 600; margin: 32px 0 12px; }
.md :deep(h4) { font-size: 16px; font-weight: 600; margin: 24px 0 8px; }
.md :deep(:is(h2, h3, h4)) { scroll-margin-top: 100px; }
.md :deep(:is(p, ul, ol, blockquote, pre, .md-table)) { margin: 0 0 16px; }
.md :deep(:is(ul, ol)) { padding-left: 24px; }
.md :deep(li) { margin-bottom: 6px; }
.md :deep(a) { color: var(--blue); font-weight: 500; }
.md :deep(blockquote) { border-left: 3px solid var(--blue); padding: 4px 0 4px 16px; color: var(--mut); }
.md :deep(blockquote p) { margin: 0; }
.md :deep(code) { font-family: 'Roboto Mono', ui-monospace, monospace; font-size: .86em; background: var(--bg2); border: 1px solid var(--bd); border-radius: 6px; padding: 1px 5px; }
.md :deep(pre) { background: #0b1220; color: #e2e8f0; border-radius: 12px; padding: 20px; overflow-x: auto; font-size: 13px; line-height: 21px; }
.md :deep(pre code) { background: none; border: 0; padding: 0; font-size: inherit; }
.md :deep(.md-table) { overflow-x: auto; border: 1px solid var(--bd); border-radius: 12px; }
.md :deep(table) { border-collapse: collapse; width: 100%; font-size: 14px; line-height: 22px; }
.md :deep(:is(th, td)) { text-align: left; vertical-align: top; padding: 10px 14px; border-bottom: 1px solid var(--bd); min-width: 110px; }
.md :deep(th) { background: var(--bg2); font-weight: 600; }
.md :deep(tr:last-child td) { border-bottom: 0; }
</style>
