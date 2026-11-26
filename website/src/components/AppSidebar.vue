<script setup lang="ts">
// Sidebar of the dashboard preview. AppWindow sizes it with container queries:
// full width, icon rail, or an overlay drawer inside the preview window.
import { ref } from 'vue'
import { appNav } from '../data/app'

defineEmits<{ close: []; home: [] }>()
const closeButton = ref<HTMLButtonElement | null>(null)
defineExpose({ focus: () => closeButton.value?.focus() })
</script>

<template>
  <nav class="side" aria-label="Preview navigation">
    <div class="side__row">
      <span class="side__logo" aria-hidden="true"><svg width="20" height="20" viewBox="0 0 64 64" fill="none"><circle cx="32" cy="36" r="24" stroke="currentColor" stroke-width="5" /><path d="M32 5v7M26 5h12M23 29h18L23 44h18" stroke="currentColor" stroke-width="5" stroke-linecap="round" stroke-linejoin="round" /></svg></span>
      <span class="side__text side__two"><span style="font-weight:600">Zeima</span><span class="side__sub">Personal workspace</span></span>
      <svg class="side__chev side__chev--brand side__text" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m7 15 5 5 5-5M7 9l5-5 5 5" /></svg>
      <button ref="closeButton" type="button" class="side__close" aria-label="Close sidebar" @click="$emit('close')">
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M18 6 6 18M6 6l12 12" /></svg>
      </button>
    </div>
    <ul class="side__list">
      <li v-for="(n, i) in appNav" :key="n.title">
        <component
          :is="i === 0 ? 'button' : 'a'"
          class="side__item"
          :class="{ 'side__item--on': i === 0, 'side__item--off': i !== 0 }"
          :type="i === 0 ? 'button' : undefined"
          :role="i === 0 ? undefined : 'link'"
          :aria-current="i === 0 ? 'page' : undefined"
          :aria-disabled="i === 0 ? undefined : 'true'"
          :title="i === 0 ? n.title : `${n.title} (not part of this preview)`"
          @click="i === 0 && $emit('home')"
        >
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path :d="n.d" /></svg>
          <span class="side__text">{{ n.title }}</span>
        </component>
      </li>
    </ul>
    <div class="side__row">
      <span class="side__avatar" aria-hidden="true">A</span>
      <span class="side__text side__status">Demo data</span>
      <svg class="side__chev side__text" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m7 15 5 5 5-5M7 9l5-5 5 5" /></svg>
    </div>
  </nav>
</template>

<style scoped>
.side { height: 100%; min-height: 0; display: flex; flex-direction: column; gap: 8px; padding: 8px; background: var(--sidebar); border-right: 1px solid var(--border); }
.side__row { display: flex; flex: none; align-items: center; gap: 8px; height: 48px; padding: 0 4px; }
.side__logo, .side__avatar { width: 32px; height: 32px; flex: none; border-radius: 10px; display: flex; align-items: center; justify-content: center; }
.side__logo { background: #2563eb; color: #fff; }
.side__avatar { border-radius: 999px; background: var(--muted); font-weight: 600; }
.side__two { display: flex; flex-direction: column; line-height: 16px; min-width: 0; flex: 1; }
.side__two > span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.side__sub { font-size: .85em; color: var(--muted-foreground); }
.side__status { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: .85em; color: var(--muted-foreground); }
.side__chev { flex: none; margin-left: auto; opacity: .6; }
.side__list { flex: 1; min-height: 0; overflow: hidden auto; margin: 0; padding: 0; list-style: none; display: flex; flex-direction: column; gap: 4px; }
.side__item { display: flex; align-items: center; gap: 8px; width: 100%; height: 32px; padding: 0 8px; border: 0; border-radius: 8px; background: transparent; color: var(--foreground); font: inherit; text-align: left; white-space: nowrap; }
.side__item svg { flex: none; }
.side__item .side__text { overflow: hidden; text-overflow: ellipsis; min-width: 0; }
.side__item--on { background: var(--accent); font-weight: 500; cursor: pointer; }
.side__item--off { cursor: default; }
.v-application a.side__item--off { color: var(--foreground); }
.side__close { display: none; width: 28px; height: 28px; flex: none; border: 0; border-radius: 8px; background: transparent; color: var(--foreground); align-items: center; justify-content: center; cursor: pointer; }
.side__close:hover { background: var(--accent); }
</style>
