<script setup lang="ts">
import { ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import ZeimaLogo from './ZeimaLogo.vue'
import { useTimer } from '../composables/useTimer'
import { useSiteTheme } from '../composables/useSiteTheme'

const drawer = ref(false)
const route = useRoute()
watch(() => route.fullPath, () => { drawer.value = false })

const { state, clock, entry, toggle, stop } = useTimer()
const { isDark, toggle: toggleTheme } = useSiteTheme()

const PAUSE = 'M14 4h4v16h-4zM6 4h4v16H6z'
const PLAY = 'M6 3l14 9-14 9z'

interface NavLink {
  label: string
  to: string
  /** Optional links are hidden first when space runs out. */
  opt?: boolean
}

const nav: NavLink[] = [
  { label: 'Features', to: '/#features' },
  { label: 'For teams', to: '/#teams' },
  { label: 'Pricing', to: '/#pricing', opt: true },
  { label: 'Documentation', to: '/docs' },
  { label: 'Changelog', to: '/changelog', opt: true },
]
</script>

<template>
  <v-app-bar flat height="84" class="zh" :class="{ 'zh--timer': !!entry }" role="banner">
    <div class="zh__in">
      <router-link to="/" aria-label="Zeima home" class="zh__brand" @click="drawer = false">
        <ZeimaLogo :size="30" />
        <span class="zh__word">zeima</span>
      </router-link>

      <nav aria-label="Main" class="zh__nav">
        <router-link v-for="n in nav" :key="n.to" :to="n.to" class="z-link" :class="{ 'zh-opt': n.opt }">{{ n.label }}</router-link>
      </nav>

      <div class="zh__right">
        <div v-if="entry" role="group" aria-label="Running timer" :title="entry.proj ? entry.proj.name : ''" class="zh__timer">
          <span class="zh__timer-info">
            <span class="zh__dot" :style="{ background: state.run ? '#22c55e' : '#f59e0b' }"></span>
            <span class="zh-hide-sm zh__timer-label">{{ entry.act.name }}</span>
            <span class="z-mono" :style="{ color: state.run ? 'var(--fg)' : 'var(--mut)' }" style="flex:none;font-variant-numeric:tabular-nums">{{ clock }}</span>
          </span>
          <button type="button" class="zh__ibtn" :aria-label="state.run ? 'Pause' : 'Resume'" @click="toggle">
            <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path :d="state.run ? PAUSE : PLAY" /></svg>
          </button>
          <button type="button" class="zh__ibtn" aria-label="Stop" @click="stop">
            <svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor" stroke="currentColor" stroke-width="2" stroke-linejoin="round" aria-hidden="true"><path d="M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z" /></svg>
          </button>
        </div>

        <router-link to="/talk" class="z-link zh-hide-sm zh__talk">Talk to us</router-link>

        <button type="button" class="zh__theme" :aria-label="isDark ? 'Switch to light theme' : 'Switch to dark theme'" :title="isDark ? 'Light theme' : 'Dark theme'" @click="toggleTheme">
          <svg v-if="isDark" width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><circle cx="12" cy="12" r="4" /><path d="M12 2v2M12 20v2M4.93 4.93l1.41 1.41M17.66 17.66l1.41 1.41M2 12h2M20 12h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41" /></svg>
          <svg v-else width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9z" /></svg>
        </button>

        <v-btn to="/#download" class="zh__download" height="44" rounded="lg" variant="flat" :ripple="false">Download</v-btn>

        <button type="button" class="zh__menu zh-show-sm" aria-label="Open menu" :aria-expanded="drawer" @click="drawer = !drawer">
          <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M3 6h18M3 12h18M3 18h18" /></svg>
        </button>
      </div>
    </div>
  </v-app-bar>

  <v-navigation-drawer v-model="drawer" temporary location="right" width="280" aria-label="Menu" class="zh-drawer">
    <v-list nav density="comfortable" style="background:transparent">
      <v-list-item v-for="n in nav" :key="n.to" :to="n.to" :title="n.label" :active="route.fullPath === n.to" rounded="lg" />
      <v-list-item to="/talk" title="Talk to us" rounded="lg" />
      <v-list-item to="/contact" title="Contact" rounded="lg" />
    </v-list>
  </v-navigation-drawer>
</template>

<style>
.zh.v-app-bar { background: color-mix(in srgb, var(--bg) 88%, transparent) !important; -webkit-backdrop-filter: blur(14px); backdrop-filter: blur(14px); border-bottom: 1px solid var(--bd); color: var(--fg) !important; }
.zh .v-toolbar__content { padding: 0 !important; }
.zh__in { width: 100%; max-width: 1280px; margin: 0 auto; padding: 20px 32px; display: flex; align-items: center; gap: 16px; }
.zh__brand { display: flex; align-items: center; gap: 10px; text-decoration: none; }
.zh__word { font-size: 22px; line-height: 1; font-weight: 600; letter-spacing: -0.03em; }
.zh__nav { display: flex; margin-left: 40px; gap: 28px; font-size: 15px; font-weight: 500; white-space: nowrap; flex: 0 0 auto; }
.zh__nav a { text-decoration: none; color: var(--mut); }
.zh__nav a:hover { color: var(--blue); }
.zh__right { margin-left: auto; display: flex; align-items: center; gap: 12px; min-width: 0; }
.zh__timer { display: flex; align-items: center; gap: 2px; flex: 0 1 auto; min-width: 0; max-width: 300px; border: 1px solid var(--bd); border-radius: 999px; padding: 3px; font-size: 14px; line-height: 20px; background: var(--bg); }
.zh__timer-info { height: 34px; display: flex; align-items: center; gap: 8px; padding: 0 10px; min-width: 0; }
.zh__timer-label { font-weight: 500; max-width: 120px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.zh__dot { width: 10px; height: 10px; border-radius: 999px; flex: none; }
.zh__ibtn { width: 34px; height: 34px; border: 0; border-radius: 999px; background: transparent; color: var(--fg); display: flex; align-items: center; justify-content: center; cursor: pointer; }
.zh__ibtn:hover, .zh__theme:hover, .zh__menu:hover { background: var(--bg2); }
.zh__talk { text-decoration: none; font-size: 15px; font-weight: 500; padding: 0 8px; }
.zh__theme, .zh__menu { width: 44px; height: 44px; border: 0; border-radius: 12px; background: transparent; color: var(--fg); display: inline-flex; align-items: center; justify-content: center; cursor: pointer; flex: none; }
.zh .zh__download.v-btn { padding: 0 20px; background: var(--fg) !important; color: var(--bg) !important; font-size: 15px; font-weight: 500; }
.zh-show-sm { display: none !important; }
@media (max-width: 1240px) { .zh--timer .zh-opt { display: none; } }
@media (max-width: 820px) {
  .zh__nav, .zh-hide-sm { display: none !important; }
  .zh-show-sm { display: inline-flex !important; }
  .zh__in { padding: 20px 16px; gap: 8px; }
  .zh__right { gap: 6px; }
}
@media (max-width: 420px) { .zh .zh__download.v-btn { padding: 0 12px; } .zh__word { font-size: 20px; } }
.zh-drawer { background: var(--bg) !important; color: var(--fg) !important; }
</style>
