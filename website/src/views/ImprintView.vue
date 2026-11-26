<script setup lang="ts">
import { imprintRows } from '../data/legal'
</script>

<template>
  <main class="im">
    <header class="z-rise" style="display:flex;flex-direction:column;gap:20px">
      <span class="z-eyebrow">Imprint</span>
      <h1 class="z-h1" style="text-wrap:initial">Who is behind Zeima.</h1>
    </header>

    <dl style="margin:0;border-top:1px solid var(--bd)">
      <div v-for="r in imprintRows" :key="r.k" style="display:flex;flex-wrap:wrap;gap:6px 32px;padding:22px 0;border-bottom:1px solid var(--bd)">
        <dt style="flex:0 0 220px;font-size:15px;line-height:26px;font-weight:600">{{ r.k }}</dt>
        <dd style="flex:1 1 320px;margin:0;color:var(--mut);white-space:pre-line">{{ r.v }}</dd>
      </div>
    </dl>

    <p style="margin:0;font-size:14px;line-height:22px;color:var(--mut);max-width:44em;text-wrap:pretty">Your privacy is covered separately in <router-link to="/privacy" class="z-inline-link">Privacy</router-link>. Want to reach us? Use <router-link to="/contact" class="z-inline-link">Contact</router-link>.</p>
  </main>
</template>

<style scoped>
.im { max-width: 880px; margin: 0 auto; padding: 64px 32px 120px; display: flex; flex-direction: column; gap: 56px; }
@media (max-width: 600px) { .im { padding: 40px 16px 72px; gap: 40px; } }
</style>
