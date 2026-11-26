<script setup lang="ts">
import { ref } from 'vue'
import { links } from '../data/links'

interface Channel {
  title: string
  body: string
  cta: string
  to?: string
  href?: string
}
interface ContactForm {
  name: string
  mail: string
  topic: string
  ver: string
  msg: string
}

const channels: Channel[] = [
  { title: 'Support', body: 'Help with the app, sync or a server you run. Include your version from Settings, About.', cta: links.supportEmail || '[SUPPORT EMAIL]', href: links.supportEmail && `mailto:${links.supportEmail}` },
  { title: 'Sales and teams', body: 'Organizations, hosting, single sign-on and licensing.', cta: 'Talk to us', to: '/talk' },
  { title: 'Security', body: 'Found a vulnerability? Write to us privately before you make it public.', cta: links.securityEmail || '[SECURITY EMAIL]', href: links.securityEmail && `mailto:${links.securityEmail}` },
  { title: 'Bug reports and ideas', body: 'Public issues are the fastest way to get a fix or a feature in front of us.', cta: links.issueTracker || '[ISSUE TRACKER LINK]', href: links.issueTracker },
]
const topics = ['Something is broken', 'I have a question', 'Feature idea', 'Billing or licence', 'Something else']
const form = ref<ContactForm>({ name: '', mail: '', topic: topics[0], ver: '', msg: '' })
// The prototype form does not send anything yet: it only prevents the default submit.
function onSubmit() {}
</script>

<template>
  <main class="contact z-wrap">
    <div class="z-rise" style="display:flex;flex-direction:column;gap:20px;max-width:760px">
      <span class="z-eyebrow">Contact</span>
      <h1 class="z-h1">Questions, bugs, ideas. Pick the right door.</h1>
      <p class="z-lead">Zeima is in alpha, so a bug report or a missing feature is the most useful thing you can send us.</p>
    </div>

    <div class="contact__body">
      <div class="contact__channels z-rise">
        <div v-for="c in channels" :key="c.title" class="zp-card ch">
          <span style="font-size:18px;line-height:26px;font-weight:600">{{ c.title }}</span>
          <span style="font-size:15px;line-height:24px;color:var(--mut);text-wrap:pretty">{{ c.body }}</span>
          <router-link v-if="c.to" :to="c.to" class="ch__cta">{{ c.cta }} <span aria-hidden="true">→</span></router-link>
          <a v-else-if="c.href" :href="c.href" class="ch__cta">{{ c.cta }} <span aria-hidden="true">→</span></a>
          <span v-else class="ch__cta" style="color:var(--mut)">{{ c.cta }}</span>
        </div>
      </div>

      <form class="zp-card zp-card--still contact__form z-rise" @submit.prevent="onSubmit">
        <h2 style="margin:0;font-size:24px;line-height:30px;font-weight:600;letter-spacing:-0.02em">Send a message</h2>
        <div class="fld"><label for="c-name" class="z-field-label">Your name</label><v-text-field id="c-name" v-model="form.name" class="z-field" variant="outlined" hide-details autocomplete="name" /></div>
        <div class="fld"><label for="c-mail" class="z-field-label">Email</label><v-text-field id="c-mail" v-model="form.mail" type="email" class="z-field" variant="outlined" hide-details autocomplete="email" /></div>
        <div class="fld"><label for="c-topic" class="z-field-label">Topic</label><v-select id="c-topic" v-model="form.topic" :items="topics" class="z-field" variant="outlined" hide-details /></div>
        <div class="fld"><label for="c-ver" class="z-field-label">App version and system <span style="color:var(--mut);font-weight:400">(optional)</span></label>
          <v-text-field id="c-ver" v-model="form.ver" class="z-field z-mono" variant="outlined" hide-details placeholder="1.0.0-alpha.6 on Linux" /></div>
        <div class="fld"><label for="c-msg" class="z-field-label">Message</label><v-textarea id="c-msg" v-model="form.msg" class="z-field" variant="outlined" hide-details rows="5" auto-grow /></div>
        <v-btn type="submit" height="52" block rounded="lg" size="large" class="z-btn" style="font-size:17px;font-weight:500;background:var(--fg)!important;color:var(--bg)!important">Send message</v-btn>
        <span style="font-size:13px;line-height:20px;color:var(--mut)">We use your details only to reply to this message. See <router-link to="/privacy" style="color:var(--blue)">Privacy</router-link>.</span>
      </form>
    </div>
  </main>
</template>

<style scoped>
.contact { padding-top: 64px; padding-bottom: 112px; display: flex; flex-direction: column; gap: 56px; }
.contact__body { display: flex; flex-wrap: wrap; gap: 40px 72px; align-items: flex-start; }
.contact__channels { flex: 1 1 360px; min-width: 0; display: flex; flex-direction: column; gap: 16px; }
.ch { background: var(--card); border: 1px solid var(--fbd); border-radius: 18px; padding: 24px; display: flex; flex-direction: column; gap: 6px; }
.ch__cta { margin-top: 6px; font-size: 15px; font-weight: 500; color: var(--blue); text-decoration: none; }
.contact__form { flex: 1 1 440px; min-width: 0; max-width: 600px; margin: 0 auto; background: var(--card); border: 1px solid var(--fbd); border-radius: 24px; padding: 36px; display: flex; flex-direction: column; gap: 22px; box-shadow: 0 30px 60px -30px rgba(15,23,42,.25); }
.fld { display: flex; flex-direction: column; gap: 8px; min-width: 0; }
.z-mono :deep(input) { font-family: 'Roboto Mono', ui-monospace, monospace; font-size: 15px; }
@media (max-width: 600px) { .contact { padding-top: 40px; padding-bottom: 72px; } .contact__form { padding: 24px 18px; } }
</style>
