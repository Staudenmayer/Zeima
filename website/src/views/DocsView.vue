<script setup lang="ts">
import { computed, ref } from 'vue'
import { docSections, docGroups, docShortcuts, type Doc } from '../data/docs'
import { docText, isDocSlug } from '../data/docPages'

const q = ref('')

/** Every word must appear in the card or in the text of its page. */
const results = computed(() => {
  const words = (q.value ?? '').toLowerCase().split(/\s+/).filter(Boolean)
  const matches = (d: Doc) => {
    const slug = d.to.replace('/docs/', '')
    const text = `${d.title} ${d.body} ${isDocSlug(slug) ? docText(slug) : ''}`.toLowerCase()
    return words.every((w) => text.includes(w))
  }
  return {
    searching: words.length > 0,
    sections: docSections.map((s) => ({ ...s, docs: s.docs.filter(matches) })).filter((s) => s.docs.length),
  }
})
const groups = computed(() => (results.value.searching ? results.value.sections : docGroups))
</script>

<template>
  <section style="background:var(--bg2);border-top:1px solid var(--bd);border-bottom:1px solid var(--bd)">
    <div class="z-wrap z-rise docs-hero">
      <div style="flex:1 1 440px;display:flex;flex-direction:column;gap:20px;max-width:680px">
        <span class="z-eyebrow">Documentation</span>
        <h1 class="z-h1">Everything from first shortcut to your own server.</h1>
      </div>
      <div style="flex:1 1 320px;max-width:440px;display:flex;flex-direction:column;gap:8px">
        <label for="d-search" class="z-field-label">Search the docs</label>
        <v-text-field id="d-search" v-model="q" type="search" placeholder="Quick switch, Helm, addons …" variant="outlined" hide-details class="z-field docs-search" style="--v-input-control-height:52px" bg-color="surface">
          <template #prepend-inner>
            <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="var(--mut)" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m21 21-4.34-4.34M11 19a8 8 0 1 0 0-16 8 8 0 0 0 0 16z" /></svg>
          </template>
        </v-text-field>
      </div>
    </div>
  </section>

  <main class="z-wrap docs-main">
    <nav aria-label="Documentation sections" class="docs-side">
      <span class="z-label-up" style="margin-bottom:8px">Sections</span>
      <router-link v-for="g in groups" :key="g.id" :to="{ path: '/docs', hash: '#' + g.id }" class="z-link" style="text-decoration:none;padding:6px 0;font-weight:500">{{ g.title }}</router-link>
    </nav>

    <div style="flex:1 1 640px;min-width:0;display:flex;flex-direction:column;gap:72px">
      <section v-show="!results.searching" id="start" style="display:flex;flex-direction:column;gap:24px">
        <h2 class="z-h2-sm">Start here</h2>
        <p style="margin:0;color:var(--mut);max-width:40em;text-wrap:pretty">Install the app, and Zeima sits in your tray. A setup wizard walks you through your work schedule and country. Your data is stored in <span class="z-mono" style="font-size:14px">zeima.db</span> in the app data folder, shown under Settings, About.</p>
        <div class="zp-card" style="border:1px solid var(--bd);border-radius:16px;overflow:hidden;background:var(--card)">
          <div v-for="s in docShortcuts" :key="s.label" class="sc-row">
            <span style="font-weight:500">{{ s.label }}</span>
            <span style="display:flex;align-items:center;gap:16px"><span style="font-size:14px;color:var(--mut)">{{ s.note }}</span><kbd class="z-kbd" style="background:var(--bg2)">{{ s.keys }}</kbd></span>
          </div>
          <div style="padding:14px 20px;font-size:14px;color:var(--mut)">Defaults. All three are configurable in Settings.</div>
        </div>
      </section>

      <p v-if="results.searching && !results.sections.length" role="status" style="margin:0;color:var(--mut)">No pages match “{{ q }}”.</p>

      <section v-for="sec in results.sections" :id="sec.id" :key="sec.id" style="display:flex;flex-direction:column;gap:24px">
        <div style="display:flex;flex-direction:column;gap:8px"><h2 class="z-h2-sm">{{ sec.title }}</h2><p style="margin:0;color:var(--mut);max-width:40em;text-wrap:pretty">{{ sec.intro }}</p></div>
        <div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(min(280px,100%),1fr));gap:16px">
          <router-link v-for="d in sec.docs" :key="d.title" :to="d.to" class="zp-card doc">
            <span style="font-size:17px;line-height:24px;font-weight:600">{{ d.title }} <span aria-hidden="true" style="color:var(--blue)">→</span></span>
            <span style="font-size:14px;line-height:22px;color:var(--mut);text-wrap:pretty">{{ d.body }}</span>
          </router-link>
        </div>
      </section>
    </div>
  </main>
</template>

<style scoped>
.docs-hero { padding-top: 72px; padding-bottom: 72px; display: flex; flex-wrap: wrap; gap: 32px 64px; align-items: flex-end; justify-content: space-between; }
.docs-main { padding-top: 72px; padding-bottom: 120px; display: flex; flex-wrap: wrap; gap: 56px 72px; align-items: flex-start; }
.docs-side { flex: 0 1 220px; min-width: 180px; display: flex; flex-direction: column; gap: 6px; font-size: 15px; }
.sc-row { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 8px 16px; padding: 16px 20px; border-bottom: 1px solid var(--bd); }
.doc { display: flex; flex-direction: column; gap: 6px; background: var(--card); border: 1px solid var(--bd); border-radius: 16px; padding: 22px; text-decoration: none; }
.docs-search :deep(.v-field) { border-radius: 12px; background: var(--card); }
.docs-search :deep(.v-field__outline) { color: var(--bd); }
section[id] { scroll-margin-top: 100px; }
@media (max-width: 600px) { .docs-hero { padding-top: 40px; padding-bottom: 40px; } .docs-main { padding-top: 40px; padding-bottom: 72px; } }
</style>
