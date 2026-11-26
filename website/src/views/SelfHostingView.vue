<script setup lang="ts">
import { ref, computed } from 'vue'
import SegmentedControl from '../components/SegmentedControl.vue'
import { methods, methodTabs, pieces, afterSteps, type MethodId } from '../data/selfhosting'

const tab = ref<MethodId>('compose')
const method = computed(() => methods[tab.value])
</script>

<template>
  <main class="sh">
    <header class="z-rise" style="display:flex;flex-direction:column;gap:20px;max-width:760px">
      <router-link to="/docs" style="font-size:14px;line-height:20px;color:var(--mut);text-decoration:none">← Documentation</router-link>
      <h1 class="z-h1">Self-hosting guide</h1>
      <p class="z-lead">Run the Zeima server on your own hardware: sync, organizations, presence and approvals, with your data and your sign-in. The apps keep working offline either way.</p>
    </header>

    <section style="display:flex;flex-direction:column;gap:28px">
      <h2 class="z-h2-sm">What you run</h2>
      <p style="margin:0;color:var(--mut);max-width:44em;text-wrap:pretty">Every way of running it has the same pieces. People's machines reach the API at your <span class="z-mono" style="font-size:14px">PUBLIC_URL</span> and sign in at <span class="z-mono" style="font-size:14px">ID_URL</span>. Choose both carefully: tokens carry the sign-in address, so it must not change later.</p>
      <div class="zp-card zp-card--still" role="img" aria-label="Diagram: HTTPS entry point, then the API and Keycloak, which both use PostgreSQL" style="display:flex;flex-wrap:wrap;align-items:stretch;gap:12px;background:var(--bg2);border:1px solid var(--bd);border-radius:20px;padding:28px">
        <div v-for="p in pieces" :key="p.title" style="flex:1 1 180px;display:flex;align-items:center;gap:12px">
          <div class="zp-card" style="flex:1;background:var(--card);border:1px solid var(--bd);border-radius:14px;padding:18px;display:flex;flex-direction:column;gap:4px;height:100%">
            <span style="font-weight:600;font-size:16px;line-height:22px">{{ p.title }}</span>
            <span style="font-size:13px;line-height:20px;color:var(--mut)">{{ p.note }}</span>
          </div>
          <span aria-hidden="true" style="color:var(--blue);font-size:20px" :style="{ display: p.arrow ? 'block' : 'none' }">→</span>
        </div>
      </div>
    </section>

    <section style="display:flex;flex-direction:column;gap:28px">
      <h2 class="z-h2-sm">Choose how to run it</h2>
      <SegmentedControl v-model="tab" :options="methodTabs" label="Installation method" variant="theme" />
      <div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(min(420px,100%),1fr));gap:32px;align-items:start">
        <div style="display:flex;flex-direction:column;gap:12px">
          <h3 style="margin:0;font-size:22px;line-height:28px;font-weight:600">{{ method.title }}</h3>
          <p style="margin:0;color:var(--mut);text-wrap:pretty">{{ method.body }}</p>
          <ul style="margin:8px 0 0;padding:0;list-style:none;display:flex;flex-direction:column;gap:10px">
            <li v-for="pt in method.points" :key="pt" style="display:flex;gap:10px;font-size:15px;line-height:24px"><svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="var(--blue)" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" style="flex:none;margin-top:3px"><path d="M20 6 9 17l-5-5" /></svg><span>{{ pt }}</span></li>
          </ul>
          <router-link :to="method.guide.to" class="z-inline-link" style="margin-top:8px">Full guide: {{ method.guide.label }} →</router-link>
        </div>
        <div class="zp-card" style="background:#0b1220;color:#e2e8f0;border-radius:16px;padding:24px;overflow-x:auto">
          <div style="font-size:12px;line-height:16px;letter-spacing:.06em;text-transform:uppercase;color:#a5b2c6;margin-bottom:14px">{{ method.label }}</div>
          <pre class="z-mono" style="margin:0;font-size:13px;line-height:22px;white-space:pre" tabindex="0">{{ method.code }}</pre>
        </div>
      </div>
    </section>

    <section style="display:flex;flex-direction:column;gap:28px">
      <h2 class="z-h2-sm">Then</h2>
      <ol style="margin:0;padding:0;list-style:none;display:grid;grid-template-columns:repeat(auto-fit,minmax(min(300px,100%),1fr));gap:16px">
        <li v-for="n in afterSteps" :key="n.n" class="zp-card" style="background:var(--card);border:1px solid var(--bd);border-radius:16px;padding:24px;display:flex;flex-direction:column;gap:8px">
          <span class="z-mono" style="font-size:13px;color:var(--blue);font-weight:500">{{ n.n }}</span>
          <span style="font-size:18px;line-height:26px;font-weight:600">{{ n.title }}</span>
          <span style="font-size:15px;line-height:24px;color:var(--mut);text-wrap:pretty">{{ n.body }}</span>
          <router-link :to="n.to" class="z-inline-link" style="font-size:14px" :aria-label="'Read more: ' + n.title">Read more →</router-link>
        </li>
      </ol>
    </section>

    <section class="zp-card" style="background:var(--bg2);border:1px solid var(--bd);border-radius:20px;padding:36px;display:flex;flex-wrap:wrap;align-items:center;gap:20px 40px;justify-content:space-between">
      <div style="flex:1 1 360px;display:flex;flex-direction:column;gap:6px"><span style="font-size:22px;line-height:30px;font-weight:600;letter-spacing:-0.01em">Want help planning it?</span><span style="color:var(--mut)">Tell us your size, sign-in and compliance needs and we will say what fits.</span></div>
      <v-btn to="/talk" color="primary" height="48" rounded="lg" variant="flat" style="padding:0 24px;font-weight:500">Talk to us</v-btn>
    </section>
  </main>
</template>

<style scoped>
.sh { max-width: 1080px; margin: 0 auto; padding: 64px 32px 120px; display: flex; flex-direction: column; gap: 88px; }
@media (max-width: 600px) { .sh { padding: 40px 16px 72px; gap: 56px; } }
</style>
