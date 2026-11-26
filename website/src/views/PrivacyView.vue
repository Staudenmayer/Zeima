<script setup lang="ts">
import { privacySummary, privacySections } from '../data/legal'
</script>

<template>
  <main class="pv">
    <header class="z-rise" style="display:flex;flex-direction:column;gap:20px;max-width:760px">
      <span class="z-eyebrow">Privacy</span>
      <h1 class="z-h1">Zeima tracks your time. Not you.</h1>
      <p class="z-lead">The short version first, then the details. Last updated [DATE].</p>
    </header>

    <section aria-label="In short" style="display:grid;grid-template-columns:repeat(auto-fit,minmax(min(280px,100%),1fr));gap:16px">
      <div v-for="s in privacySummary" :key="s.title" class="zp-card" style="background:var(--bg2);border:1px solid var(--bd);border-radius:18px;padding:28px;display:flex;flex-direction:column;gap:10px">
        <svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="var(--blue)" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path :d="s.d" /></svg>
        <span style="font-size:20px;line-height:28px;font-weight:600;letter-spacing:-0.01em">{{ s.title }}</span>
        <span style="font-size:15px;line-height:24px;color:var(--mut);text-wrap:pretty">{{ s.body }}</span>
      </div>
    </section>

    <div style="display:flex;flex-wrap:wrap;gap:48px 72px;align-items:flex-start">
      <nav aria-label="On this page" style="flex:0 1 220px;min-width:180px;display:flex;flex-direction:column;gap:4px;font-size:15px">
        <span class="z-label-up" style="margin-bottom:8px">On this page</span>
        <router-link v-for="s in privacySections" :key="s.id" :to="{ path: '/privacy', hash: '#' + s.id }" class="z-link" style="text-decoration:none;padding:5px 0;font-weight:500">{{ s.title }}</router-link>
      </nav>
      <article style="flex:1 1 560px;min-width:0;max-width:720px;display:flex;flex-direction:column;gap:48px">
        <section v-for="s in privacySections" :id="s.id" :key="s.id" style="display:flex;flex-direction:column;gap:14px;scroll-margin-top:100px">
          <h2 style="margin:0;font-size:26px;line-height:34px;font-weight:600;letter-spacing:-0.02em">{{ s.title }}</h2>
          <p v-for="p in s.paras" :key="p" style="margin:0;color:var(--mut);text-wrap:pretty">{{ p }}</p>
        </section>
      </article>
    </div>
  </main>
</template>

<style scoped>
.pv { max-width: 1080px; margin: 0 auto; padding: 64px 32px 120px; display: flex; flex-direction: column; gap: 64px; }
@media (max-width: 600px) { .pv { padding: 40px 16px 72px; gap: 40px; } }
</style>
