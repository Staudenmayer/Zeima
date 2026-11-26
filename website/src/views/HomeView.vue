<script setup lang="ts">
import { links } from '../data/links'
import { ref, computed, onMounted } from 'vue'
import AppWindow from '../components/AppWindow.vue'
import QuickSwitchPanel from '../components/QuickSwitchPanel.vue'
import SegmentedControl from '../components/SegmentedControl.vue'
import { version, promises, shortcuts, week, weekChips, reports, features, people, orgFeatures, plans, faq, osList, type OsId } from '../data/home'

const os = ref<OsId>('linux')
onMounted(() => {
  try {
    const p = (navigator.userAgent || '').toLowerCase()
    if (p.indexOf('win') > -1) os.value = 'windows'
    else if (p.indexOf('mac') > -1) os.value = 'macos'
  } catch {}
})
const osLabel = computed(() => (osList.find((o) => o.id === os.value) || osList[2]).label)
const downloadUrl = computed(() => links.download[os.value])
</script>

<template>
  <div class="home">
    <!-- HERO -->
    <section id="top" class="hero z-wrap">
      <svg aria-hidden="true" width="760" height="760" viewBox="0 0 64 64" fill="none" class="hero__ring">
        <circle cx="32" cy="36" r="24" stroke="var(--tint)" stroke-width="5" />
        <path d="M32 5v7M26 5h12" stroke="var(--tint)" stroke-width="5" stroke-linecap="round" />
        <g class="hand"><path d="M32 36V15" stroke="var(--blue)" stroke-width="1.2" stroke-linecap="round" opacity=".55" /><circle cx="32" cy="14" r="1.6" fill="var(--blue)" /></g>
        <g class="hand2"><path d="M32 36V21" stroke="var(--blue)" stroke-width="1.6" stroke-linecap="round" opacity=".35" /></g>
      </svg>

      <div class="hero__copy">
        <div class="z-rise-h hero__badge">
          <span style="background:var(--blue);color:#fff;border-radius:999px;padding:0 8px;font-weight:500;font-size:12px">Alpha</span>
          <span>Version {{ version }} is out for Windows, macOS and Linux</span>
        </div>
        <h1 class="z-rise-h2 hero__h1">Track time in two seconds. Then forget about it.</h1>
        <p class="z-rise-h3 hero__lead">Zeima lives in your system tray. Start, switch or pause an activity with one shortcut, keep every entry on your own machine, and get flexitime and absences that add up correctly.</p>
        <div class="z-rise-h3" style="display:flex;flex-wrap:wrap;align-items:center;gap:12px 20px">
          <v-btn to="/#download" color="primary" height="52" rounded="lg" variant="flat" class="z-btn hero__cta">
            <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" style="margin-right:10px"><path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4M7 10l5 5 5-5M12 15V3" /></svg>
            Download for free
          </v-btn>
          <router-link to="/#teams" class="z-link" style="display:inline-flex;align-items:center;gap:6px;height:52px;font-size:17px;font-weight:500;text-decoration:none;color:var(--fg)">For teams and businesses <span aria-hidden="true">→</span></router-link>
        </div>
        <p style="margin:0;font-size:14px;line-height:20px;color:var(--mut)">Free forever for one person. No account, no network needed.</p>
      </div>

      <!-- The app window: an interactive demo of the Dashboard. Its timer is shared with the header and the quick switch. -->
      <div class="z-rise-h2 hero__embed">
        <div class="zt hero__dash">
          <AppWindow />
        </div>
      </div>
    </section>

    <!-- PROMISES strip -->
    <section aria-label="Principles" style="border-top:1px solid var(--bd);border-bottom:1px solid var(--bd);background:var(--bg2)">
      <div class="z-wrap" style="padding-top:28px;padding-bottom:28px;display:grid;grid-template-columns:repeat(auto-fit,minmax(min(230px,100%),1fr));gap:24px 32px">
        <div v-for="p in promises" :key="p.title" style="display:flex;gap:14px;align-items:flex-start">
          <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="var(--blue)" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" style="flex:none;margin-top:2px"><path :d="p.d" /></svg>
          <div style="display:flex;flex-direction:column;gap:2px"><span style="font-weight:600;font-size:16px;line-height:22px">{{ p.title }}</span><span style="font-size:14px;line-height:20px;color:var(--mut)">{{ p.body }}</span></div>
        </div>
      </div>
    </section>

    <!-- QUICK SWITCH -->
    <section id="features" style="background:var(--bg2);border-top:1px solid var(--bd);border-bottom:1px solid var(--bd)">
      <div class="z-wrap sec-pad" style="padding-top:112px;padding-bottom:112px;display:flex;flex-wrap:wrap;align-items:center;gap:64px">
        <div style="flex:1 1 400px;min-width:0;max-width:520px;display:flex;flex-direction:column;gap:24px">
          <span class="z-eyebrow">Quick switch</span>
          <h2 class="z-h2">One shortcut. One line. You're tracking.</h2>
          <p style="margin:0;font-size:18px;line-height:1.6;color:var(--mut);text-wrap:pretty">Press the shortcut from any app, search an activity, add an @project and any #tags, and hit Enter. Already tracking? The same box edits the note, project and tags of the running entry. Your hands never leave the keyboard.</p>
          <div style="display:flex;flex-direction:column;border-top:1px solid var(--bd)">
            <div v-for="s in shortcuts" :key="s.label" style="display:flex;align-items:center;justify-content:space-between;gap:16px;padding:14px 0;border-bottom:1px solid var(--bd)">
              <span style="font-size:15px;line-height:22px;color:var(--fg)">{{ s.label }}</span>
              <kbd class="z-kbd">{{ s.keys }}</kbd>
            </div>
          </div>
        </div>
        <div style="flex:1 1 440px;min-width:0;max-width:640px;margin:0 auto">
          <QuickSwitchPanel />
        </div>
      </div>
    </section>

    <!-- FEATURES bento -->
    <section class="z-wrap sec-pad" style="padding-top:120px;padding-bottom:40px;display:flex;flex-direction:column;gap:56px">
      <div style="display:flex;flex-direction:column;gap:20px;max-width:760px">
        <span class="z-eyebrow">Everything else</span>
        <h2 class="z-h2">Quick to start. Exact when it counts.</h2>
        <p style="margin:0;font-size:18px;line-height:1.6;color:var(--mut);text-wrap:pretty">Tracking is only half of time management. Zeima also knows your work schedule, your breaks and your holidays, so the totals you export are totals you can defend.</p>
      </div>

      <div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(min(440px,100%),1fr));gap:20px">
        <article class="zp-card bcard bcard--lg">
          <div style="display:flex;flex-direction:column;gap:10px">
            <h3 style="margin:0;font-size:26px;line-height:32px;font-weight:600;letter-spacing:-0.02em">Work time that adds up</h3>
            <p style="margin:0;color:var(--mut);text-wrap:pretty">Schedules, automatic breaks, flexitime and overtime balance, absences and public holidays for your country. Every figure can be traced back to the entries behind it.</p>
          </div>
          <div style="display:flex;align-items:flex-end;gap:10px;height:132px;padding-top:8px" role="img" aria-label="Example week: hours tracked per day against an eight hour target">
            <div v-for="d in week" :key="d.day" style="flex:1;display:flex;flex-direction:column;align-items:center;gap:8px;height:100%;justify-content:flex-end">
              <span class="z-mono" style="font-size:12px;line-height:16px;color:var(--mut)">{{ d.v }}</span>
              <span class="bar" :style="{ height: d.h, background: d.bg }"></span>
              <span style="font-size:12px;line-height:16px;font-weight:500;color:var(--mut)">{{ d.day }}</span>
            </div>
          </div>
          <div style="display:flex;flex-wrap:wrap;gap:8px">
            <span v-for="c in weekChips" :key="c" style="border-radius:999px;padding:3px 10px;font-size:12px;line-height:16px;background:var(--bg2);border:1px solid var(--bd)">{{ c }}</span>
          </div>
        </article>

        <article class="zp-card bcard bcard--lg">
          <div style="display:flex;flex-direction:column;gap:10px">
            <h3 style="margin:0;font-size:26px;line-height:32px;font-weight:600;letter-spacing:-0.02em">Reports for the people who ask</h3>
            <p style="margin:0;color:var(--mut);text-wrap:pretty">Billable hours per project, cost centers for accounting, a dashboard for you. Export what finance needs and skip the copy and paste.</p>
          </div>
          <div style="flex:1;display:flex;flex-direction:column;gap:12px;justify-content:center">
            <div v-for="r in reports" :key="r.ext" style="display:flex;align-items:center;gap:14px;flex-wrap:wrap;border:1px solid var(--bd);border-radius:12px;padding:12px 16px;background:var(--bg2)">
              <span class="z-mono" style="font-size:13px;line-height:20px;font-weight:500;background:var(--fg);color:var(--bg);border-radius:6px;padding:0 8px">{{ r.ext }}</span>
              <span style="font-weight:500">{{ r.name }}</span>
              <span style="margin-left:auto;font-size:14px;color:var(--mut)">{{ r.note }}</span>
            </div>
          </div>
        </article>
      </div>

      <div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(min(280px,100%),1fr));gap:20px">
        <article v-for="f in features" :key="f.title" class="zp-card bcard" style="padding:28px;gap:14px">
          <span style="width:44px;height:44px;border-radius:12px;background:var(--tint);color:var(--blue);display:flex;align-items:center;justify-content:center"><svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path :d="f.d" /></svg></span>
          <h3 style="margin:0;font-size:20px;line-height:26px;font-weight:600;letter-spacing:-0.01em">{{ f.title }}</h3>
          <p style="margin:0;font-size:15px;line-height:24px;color:var(--mut);text-wrap:pretty">{{ f.body }}</p>
        </article>
      </div>
    </section>

    <!-- PRIVACY manifesto -->
    <section class="z-wrap sec-pad" style="padding-top:96px;padding-bottom:96px;display:flex;flex-wrap:wrap;gap:40px 72px;align-items:center">
      <h2 style="margin:0;flex:1 1 420px;min-width:0;font-size:clamp(34px,5vw,64px);line-height:1.02;font-weight:600;letter-spacing:-0.04em;text-wrap:balance">Your time is yours. Zeima tracks it, not you.</h2>
      <div style="flex:1 1 360px;min-width:0;display:flex;flex-direction:column;gap:18px;font-size:18px;line-height:1.6;color:var(--mut)">
        <p style="margin:0;text-wrap:pretty">Everything lives in a local SQLite database on your machine. Sync is an add-on, never a requirement, and a lapsed paid plan never locks your data.</p>
        <p style="margin:0;color:var(--fg);font-weight:500;text-wrap:pretty">We will never build screenshots, keystroke logging or activity spying. It is written into the product spec.</p>
      </div>
    </section>

    <!-- TEAMS -->
    <section id="teams" style="background:var(--bg2);border-top:1px solid var(--bd);border-bottom:1px solid var(--bd)">
      <div class="z-wrap sec-pad" style="padding-top:120px;padding-bottom:120px;display:flex;flex-direction:column;gap:56px">
        <div style="display:flex;flex-wrap:wrap;gap:32px 64px;align-items:flex-end;justify-content:space-between">
          <div style="flex:1 1 480px;display:flex;flex-direction:column;gap:20px;max-width:760px">
            <span class="z-eyebrow">For teams and businesses</span>
            <h2 class="z-h2">Attendance your payroll team can trust. A tracker your people will use.</h2>
          </div>
          <p style="flex:1 1 320px;max-width:420px;margin:0;font-size:18px;line-height:1.6;color:var(--mut);text-wrap:pretty">The same fast desktop app, with an organization behind it: shared projects, roles, approvals and a clear picture of who is where.</p>
        </div>

        <div style="display:flex;flex-wrap:wrap;gap:20px;align-items:stretch">
          <div class="zp-card" style="flex:1 1 420px;min-width:0;background:var(--card);border:1px solid var(--bd);border-radius:20px;padding:28px;display:flex;flex-direction:column;gap:18px">
            <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap">
              <span style="font-size:18px;line-height:24px;font-weight:600">Who is working</span>
              <span style="margin-left:auto;font-size:13px;line-height:16px;color:var(--mut)">Illustrative</span>
            </div>
            <div v-for="p in people" :key="p.name" style="display:flex;align-items:center;gap:14px;flex-wrap:wrap">
              <span style="width:40px;height:40px;border-radius:12px;background:var(--bg2);border:1px solid var(--bd);display:flex;align-items:center;justify-content:center;font-weight:600;flex:none">{{ p.initial }}</span>
              <span style="display:flex;flex-direction:column;min-width:0;flex:1 1 140px"><span style="font-weight:500;line-height:20px">{{ p.name }}</span><span style="font-size:13px;line-height:18px;color:var(--mut)">{{ p.doing }}</span></span>
              <span :style="{ background: p.chipBg, color: p.chipFg }" style="display:inline-flex;align-items:center;gap:6px;border-radius:999px;padding:3px 10px;font-size:12px;line-height:16px;font-weight:500"><span :style="{ background: p.chipFg }" style="width:6px;height:6px;border-radius:999px"></span>{{ p.where }}</span>
            </div>
          </div>
          <div style="flex:1.2 1 480px;min-width:0;display:grid;grid-template-columns:repeat(auto-fit,minmax(min(220px,100%),1fr));gap:16px;align-content:start">
            <div v-for="o in orgFeatures" :key="o.title" class="zp-card" style="background:var(--card);border:1px solid var(--bd);border-radius:16px;padding:22px;display:flex;flex-direction:column;gap:8px">
              <span style="font-weight:600;font-size:17px;line-height:24px">{{ o.title }}</span>
              <span style="font-size:14px;line-height:22px;color:var(--mut);text-wrap:pretty">{{ o.body }}</span>
            </div>
          </div>
        </div>

        <div class="zp-card" style="background:var(--inkbg);color:var(--inkfg);border-radius:20px;padding:36px 40px;display:flex;flex-wrap:wrap;align-items:center;gap:24px 48px">
          <div style="flex:1 1 380px;display:flex;flex-direction:column;gap:8px">
            <span style="font-size:24px;line-height:30px;font-weight:600;letter-spacing:-0.02em">Cloud by default. Self-hosted when you need it.</span>
            <span style="font-size:16px;line-height:24px;color:var(--inkmut);text-wrap:pretty">Run the server on your own infrastructure with Docker or Helm, with an offline license file and single sign-on through Entra ID, Google Workspace, SAML or LDAP.</span>
          </div>
          <v-btn to="/#pricing" height="48" rounded="lg" variant="flat" class="z-btn" style="padding:0 24px;font-weight:500;background:var(--inkfg)!important;color:#0b1220!important">Compare plans</v-btn>
        </div>
      </div>
    </section>

    <!-- PRICING -->
    <section id="pricing" class="z-wrap sec-pad" style="padding-top:120px;padding-bottom:120px;display:flex;flex-direction:column;gap:56px">
      <div style="display:flex;flex-direction:column;gap:20px;max-width:760px">
        <span class="z-eyebrow">Pricing</span>
        <h2 class="z-h2">Free for one. Paid when more than one needs to see it.</h2>
      </div>
      <div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(min(320px,100%),1fr));gap:20px;align-items:stretch">
        <article v-for="pl in plans" :key="pl.name" class="zp-card plan">
          <div style="display:flex;flex-direction:column;gap:6px">
            <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap"><h3 style="margin:0;font-size:20px;line-height:28px;font-weight:600">{{ pl.name }}</h3><span class="plan__tag">{{ pl.tag }}</span></div>
            <span style="font-size:14px;line-height:22px;color:var(--mut)">{{ pl.for }}</span>
          </div>
          <div style="display:flex;align-items:baseline;gap:8px;flex-wrap:wrap"><span style="font-size:44px;line-height:48px;font-weight:600;letter-spacing:-0.03em">{{ pl.price }}</span><span v-if="pl.unit" style="font-size:14px;color:var(--mut)">{{ pl.unit }}</span></div>
          <ul style="list-style:none;margin:0;padding:0;display:flex;flex-direction:column;gap:12px;flex:1">
            <li v-for="it in pl.items" :key="it" style="display:flex;gap:10px;align-items:flex-start;font-size:15px;line-height:22px">
              <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="var(--good)" stroke-width="2.5" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" style="flex:none;margin-top:2px"><path d="M20 6 9 17l-5-5" /></svg>
              <span>{{ it }}</span>
            </li>
          </ul>
          <v-btn :to="pl.to" height="48" block rounded="lg" variant="flat" class="z-btn plan__btn">{{ pl.cta }}</v-btn>
        </article>
      </div>
    </section>

    <!-- DOWNLOAD -->
    <section id="download" style="background:var(--blue);color:#ffffff">
      <div class="z-wrap sec-pad" style="padding-top:112px;padding-bottom:112px;display:flex;flex-wrap:wrap;align-items:center;gap:56px 80px">
        <div style="flex:1 1 420px;min-width:0;display:flex;flex-direction:column;gap:22px;max-width:560px">
          <h2 style="margin:0;font-size:clamp(38px,5.6vw,72px);line-height:1;font-weight:600;letter-spacing:-0.04em;text-wrap:balance">Put a stopwatch in your tray.</h2>
          <p style="margin:0;font-size:19px;line-height:1.55;text-wrap:pretty">Free to start, nothing to sign up for. Install it, press Ctrl+Shift+Space and you are tracking.</p>
        </div>
        <div class="zp-card dl">
          <SegmentedControl v-model="os" :options="osList" label="Choose your system" variant="light" />
          <div style="padding:20px 16px 16px;display:flex;flex-direction:column;gap:18px">
            <div style="display:flex;flex-direction:column;gap:4px">
              <span style="font-size:24px;line-height:30px;font-weight:600;letter-spacing:-0.02em">Zeima for {{ osLabel }}</span>
              <span style="font-size:14px;line-height:20px;color:#475569">Version {{ version }} · alpha · free</span>
            </div>
            <v-btn :href="downloadUrl || undefined" :disabled="!downloadUrl" height="52" block rounded="lg" variant="flat" class="z-btn" style="background:#0f172a!important;color:#ffffff!important;font-size:17px;font-weight:500">
              <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" style="margin-right:10px"><path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4M7 10l5 5 5-5M12 15V3" /></svg>
              {{ downloadUrl ? `Download for ${osLabel}` : 'Download not available yet' }}
            </v-btn>
            <span style="font-size:13px;line-height:20px;color:#475569">Other systems and older versions: <router-link to="/changelog" style="color:#1d4ed8">all releases</router-link>. Checksums are published with every release.</span>
          </div>
        </div>
      </div>
    </section>

    <!-- FAQ -->
    <section id="faq" class="z-wrap sec-pad" style="padding-top:120px;padding-bottom:120px;display:flex;flex-wrap:wrap;gap:48px 96px">
      <h2 style="margin:0;flex:1 1 280px;max-width:380px;font-size:clamp(32px,4vw,48px);line-height:1.05;font-weight:600;letter-spacing:-0.035em">Questions people ask before installing</h2>
      <div style="flex:2 1 480px;min-width:0;display:flex;flex-direction:column;border-top:1px solid var(--bd)">
        <div v-for="q in faq" :key="q.q" style="padding:26px 0;border-bottom:1px solid var(--bd);display:flex;flex-direction:column;gap:8px">
          <h3 style="margin:0;font-size:19px;line-height:26px;font-weight:600;letter-spacing:-0.01em">{{ q.q }}</h3>
          <p style="margin:0;color:var(--mut);text-wrap:pretty">{{ q.a }}</p>
        </div>
      </div>
    </section>
  </div>
</template>

<style scoped>
.home { overflow-x: clip; }
section[id] { scroll-margin-top: 84px; }
.hero { position: relative; padding-top: 56px; padding-bottom: 104px; display: flex; flex-wrap: wrap; align-items: center; gap: 48px; }
.hero__ring { position: absolute; right: -220px; top: -40px; pointer-events: none; opacity: .9; }
.hand { transform-origin: 32px 36px; animation: zspin 60s linear infinite; }
.hand2 { transform-origin: 32px 36px; animation: zspin 3600s linear infinite; }
.hero__copy { position: relative; flex: 1 1 440px; min-width: 0; max-width: 520px; display: flex; flex-direction: column; gap: 28px; }
.hero__badge { display: inline-flex; align-self: flex-start; align-items: center; gap: 10px; border: 1px solid var(--bd); background: var(--card); border-radius: 999px; padding: 6px 14px 6px 8px; font-size: 13px; line-height: 20px; color: var(--mut); }
.hero__h1 { margin: 0; font-size: clamp(40px,5vw,68px); line-height: 1; font-weight: 600; letter-spacing: -0.045em; text-wrap: balance; }
.hero__lead { margin: 0; font-size: clamp(18px,2vw,21px); line-height: 1.55; color: var(--mut); max-width: 34em; text-wrap: pretty; }
.hero :deep(.hero__cta.v-btn) { padding: 0 28px; font-size: 17px; font-weight: 500; box-shadow: 0 8px 24px -8px var(--blue); }
.hero__embed { position: relative; flex: 1 1 520px; min-width: 0; }
/* May reach into the right gutter, but never past the viewport edge. */
.hero__dash { width: min(800px, calc(100% + max(8px, (100vw - 1280px) / 2 + 8px))); border: 1px solid var(--border); border-radius: 20px; overflow: hidden; box-shadow: 0 40px 80px -30px rgba(15,23,42,.4), 0 2px 6px rgba(15,23,42,.06); background: var(--background); }
@media (max-width: 1180px) { .hero__embed { flex: 1 1 100%; } .hero__dash { width: 100%; } }
.bcard { background: var(--card); border: 1px solid var(--bd); border-radius: 20px; display: flex; flex-direction: column; }
.bcard--lg { padding: 32px; gap: 24px; }
.plan { background: var(--card); color: var(--fg); border: 1px solid var(--bd); border-radius: 22px; padding: 32px; display: flex; flex-direction: column; gap: 24px; }
.plan__tag { font-size: 12px; line-height: 16px; font-weight: 500; border-radius: 999px; padding: 2px 10px; background: var(--bg2); color: var(--fg); }
/* flex: none undoes v-btn--block's flex-grow, which stretched each button by its card's spare height */
.plan :deep(.plan__btn.v-btn) { flex: none; background: var(--fg) !important; color: var(--bg) !important; font-weight: 500; }
.bar { width: 100%; border-radius: 8px; }
.dl { --card-hover-bd: #bfdbfe; flex: 1 1 420px; min-width: 0; max-width: 560px; margin: 0 auto; background: #ffffff; color: #0f172a; border-radius: 22px; padding: 12px; display: flex; flex-direction: column; gap: 12px; box-shadow: 0 40px 80px -30px rgba(7,20,60,.6); }
@media (max-width: 820px) {
  .sec-pad { padding-left: 16px !important; padding-right: 16px !important; }
  .hero { padding-top: 32px; padding-bottom: 64px; padding-left: 16px; padding-right: 16px; gap: 32px; }
  .hero__ring { right: -380px; width: 560px; height: 560px; }
  .bcard--lg { padding: 24px; }
}
@media (max-width: 600px) {
  .sec-pad { padding-top: 64px !important; padding-bottom: 64px !important; }
}
</style>
