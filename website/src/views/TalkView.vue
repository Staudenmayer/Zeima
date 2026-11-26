<script setup lang="ts">
import { ref } from 'vue'

type HostingId = 'cloud' | 'self' | 'unsure'
interface HostingOption {
  id: HostingId
  title: string
  note: string
}
interface TalkForm {
  name: string
  mail: string
  company: string
  size: string
  hosting: HostingId
  msg: string
}

const steps = [
  { n: '01', title: 'We read it', body: 'Your message goes to a person who knows the product and the server.' },
  { n: '02', title: 'A short call', body: 'We cover hosting, sign-in, roles and what your payroll team needs exported.' },
  { n: '03', title: 'You try it', body: 'Start with the free app and a pilot group. Nobody is locked in.' },
]
const hosting: HostingOption[] = [
  { id: 'cloud', title: 'Cloud', note: 'We run it for you' },
  { id: 'self', title: 'Self-hosted', note: 'Docker Compose or Helm, on your servers' },
  { id: 'unsure', title: 'Not sure yet', note: '' },
]
const sizes = ['1 to 10', '11 to 50', '51 to 250', 'More than 250']
const form = ref<TalkForm>({ name: '', mail: '', company: '', size: sizes[0], hosting: 'cloud', msg: '' })
// The prototype form does not send anything yet: it only prevents the default submit.
function onSubmit() {}
</script>

<template>
  <main class="talk z-wrap">
    <div class="talk__intro z-rise">
      <span class="z-eyebrow">Talk to us</span>
      <h1 class="z-h1">Rolling Zeima out to a team?</h1>
      <p class="z-lead" style="font-size:19px">Tell us how many people you have, how you want to host it and what your payroll or works council needs to see. A person replies, not a sequence.</p>

      <ol class="talk__steps">
        <li v-for="s in steps" :key="s.n">
          <span class="z-mono" style="font-size:14px;line-height:26px;color:var(--blue);font-weight:500">{{ s.n }}</span>
          <div style="display:flex;flex-direction:column;gap:4px">
            <span style="font-weight:600;font-size:18px;line-height:26px">{{ s.title }}</span>
            <span style="color:var(--mut);font-size:15px;line-height:24px;text-wrap:pretty">{{ s.body }}</span>
          </div>
        </li>
      </ol>
      <p style="margin:0;font-size:15px;line-height:24px;color:var(--mut)">Only need the free app? <router-link to="/#download" class="z-inline-link">Download it</router-link>. Running it yourself? Start with the <router-link to="/self-hosting" class="z-inline-link">self-hosting guide</router-link>.</p>
    </div>

    <form class="zp-card zp-card--still talk__form z-rise" @submit.prevent="onSubmit">
      <div class="two">
        <div class="fld"><label for="t-name" class="z-field-label">Your name</label><v-text-field id="t-name" v-model="form.name" class="z-field" variant="outlined" hide-details autocomplete="name" /></div>
        <div class="fld"><label for="t-mail" class="z-field-label">Work email</label><v-text-field id="t-mail" v-model="form.mail" type="email" class="z-field" variant="outlined" hide-details autocomplete="email" /></div>
      </div>
      <div class="two">
        <div class="fld"><label for="t-co" class="z-field-label">Company</label><v-text-field id="t-co" v-model="form.company" class="z-field" variant="outlined" hide-details autocomplete="organization" /></div>
        <div class="fld"><label for="t-size" class="z-field-label">People who would track time</label><v-select id="t-size" v-model="form.size" :items="sizes" class="z-field" variant="outlined" hide-details /></div>
      </div>
      <div class="fld" style="gap:10px">
        <span id="t-host" class="z-field-label" style="margin-bottom:0">Where should it run?</span>
        <v-radio-group v-model="form.hosting" hide-details aria-labelledby="t-host" class="host">
          <div v-for="h in hosting" :key="h.id" class="host__opt">
            <v-radio :value="h.id" color="primary" density="comfortable" hide-details>
              <template #label><span style="font-weight:500">{{ h.title }}</span><span v-if="h.note" style="color:var(--mut);font-size:14px;margin-left:12px">{{ h.note }}</span></template>
            </v-radio>
          </div>
        </v-radio-group>
      </div>
      <div class="fld">
        <label for="t-msg" class="z-field-label">What should we know?</label>
        <v-textarea id="t-msg" v-model="form.msg" class="z-field" variant="outlined" hide-details rows="4" auto-grow />
        <span style="font-size:13px;line-height:20px;color:var(--mut)">Single sign-on, works council, a payroll system, air-gapped install. Anything that matters.</span>
      </div>
      <v-btn type="submit" color="primary" height="52" block rounded="lg" size="large" class="z-btn" style="font-size:17px;font-weight:500">Send message</v-btn>
      <span style="font-size:13px;line-height:20px;color:var(--mut)">We use your details only to reply to this message. See <router-link to="/privacy" style="color:var(--blue)">Privacy</router-link>.</span>
    </form>
  </main>
</template>

<style scoped>
.talk { padding-top: 64px; padding-bottom: 112px; display: flex; flex-wrap: wrap; gap: 56px 96px; align-items: flex-start; }
.talk__intro { flex: 1 1 420px; min-width: 0; max-width: 540px; display: flex; flex-direction: column; gap: 28px; }
.talk__steps { list-style: none; margin: 8px 0 0; padding: 0; display: flex; flex-direction: column; border-top: 1px solid var(--bd); }
.talk__steps li { display: flex; gap: 20px; padding: 22px 0; border-bottom: 1px solid var(--bd); }
.talk__form { flex: 1 1 440px; min-width: 0; max-width: 600px; margin: 0 auto; background: var(--card); border: 1px solid var(--fbd); border-radius: 24px; padding: 36px; display: flex; flex-direction: column; gap: 22px; box-shadow: 0 30px 60px -30px rgba(15,23,42,.25); }
.two { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(220px, 100%), 1fr)); gap: 22px; }
.fld { display: flex; flex-direction: column; gap: 8px; min-width: 0; }
.host :deep(.v-selection-control-group) { gap: 10px; }
.host__opt { display: flex; align-items: center; min-height: 48px; padding: 0 14px; border: 1px solid var(--fbd); border-radius: 10px; cursor: pointer; font-size: 15px; width: 100%; }
.host__opt:has(input:checked) { border-color: var(--blue); }
@media (max-width: 600px) { .talk { padding-top: 40px; padding-bottom: 72px; } .talk__form { padding: 24px 18px; } }
</style>
