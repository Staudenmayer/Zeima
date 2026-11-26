<script setup lang="ts">
import { releases, latestVersion } from '../data/changelog'
</script>

<template>
  <main class="cl">
    <header class="z-rise" style="display:flex;flex-wrap:wrap;gap:24px 48px;align-items:flex-end;justify-content:space-between">
      <div style="flex:1 1 420px;display:flex;flex-direction:column;gap:20px;max-width:700px">
        <span class="z-eyebrow">Changelog</span>
        <h1 class="z-h1">What changed, release by release.</h1>
        <p class="z-lead">Zeima is in alpha. Expect fast changes, and read the notes before you upgrade a server.</p>
      </div>
      <v-btn to="/#download" color="primary" height="48" rounded="lg" variant="flat" class="z-btn" style="padding:0 24px;font-weight:500">Get {{ latestVersion }}</v-btn>
    </header>

    <div style="display:flex;flex-wrap:wrap;gap:48px 72px;align-items:flex-start">
      <nav aria-label="Releases" style="flex:0 1 180px;min-width:150px;display:flex;flex-direction:column;gap:4px">
        <span class="z-label-up" style="margin-bottom:8px">Releases</span>
        <router-link v-for="r in releases" :key="r.id" :to="{ path: '/changelog', hash: '#' + r.id }" class="z-link z-mono" style="text-decoration:none;padding:5px 0;font-size:13px">{{ r.version }}</router-link>
      </nav>

      <div style="flex:1 1 560px;min-width:0;display:flex;flex-direction:column">
        <section v-for="r in releases" :id="r.id" :key="r.id" class="rel">
          <div style="flex:0 0 150px;display:flex;flex-direction:column;gap:6px">
            <span class="z-mono" style="font-size:18px;line-height:26px;font-weight:500">{{ r.version }}</span>
            <span style="font-size:14px;line-height:20px;color:var(--mut)">{{ r.date }}</span>
          </div>
          <div style="flex:1 1 380px;min-width:0;display:flex;flex-direction:column;gap:22px">
            <p style="margin:0;font-size:20px;line-height:30px;font-weight:600;letter-spacing:-0.01em;text-wrap:balance">{{ r.headline }}</p>
            <div v-for="g in r.groups" :key="g.name" style="display:flex;flex-direction:column;gap:10px">
              <span class="kind" :class="`kind--${g.name}`">{{ g.name }}</span>
              <ul style="margin:0;padding:0;list-style:none;display:flex;flex-direction:column;gap:8px">
                <li v-for="it in g.items" :key="it" style="display:flex;gap:12px;font-size:15px;line-height:24px;color:var(--mut)"><span aria-hidden="true" style="flex:none;width:5px;height:5px;border-radius:999px;background:var(--bd);margin-top:10px"></span><span style="text-wrap:pretty">{{ it }}</span></li>
              </ul>
            </div>
          </div>
        </section>
      </div>
    </div>
  </main>
</template>

<style scoped>
.cl { max-width: 1080px; margin: 0 auto; padding: 64px 32px 120px; display: flex; flex-direction: column; gap: 64px; }
.rel { display: flex; flex-wrap: wrap; gap: 16px 40px; padding: 40px 0; border-top: 1px solid var(--bd); scroll-margin-top: 100px; }
.kind { align-self: flex-start; border-radius: 999px; padding: 2px 10px; font-size: 12px; line-height: 18px; font-weight: 600; }
.kind--New { background: #eaf1ff; color: #1d4ed8; }
.kind--Improved { background: #eef2f7; color: #334155; }
.kind--Fixed { background: #fef3c7; color: #92400e; }
.kind--Security { background: #dcfce7; color: #166534; }
.v-theme--dark .kind--New { background: #14264d; color: #93c5fd; }
.v-theme--dark .kind--Improved { background: #1a2740; color: #cbd5e1; }
.v-theme--dark .kind--Fixed { background: #3a2a0a; color: #fbbf24; }
.v-theme--dark .kind--Security { background: #0f2e1a; color: #4ade80; }
@media (max-width: 600px) { .cl { padding: 40px 16px 72px; gap: 40px; } .rel { padding: 28px 0; } }
</style>
