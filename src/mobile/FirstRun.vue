<!-- The first start (until the country is saved) and "Run setup": language and working hours, first activities,
     optional sign-in. Same rules as the desktop's SetupWizard: applied together at the end, the country last
     but for the settings that may reload the window. -->
<script setup lang="ts">
import { Check, Plus } from '@lucide/vue'
import { computed, onBeforeUnmount, reactive, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { commands } from '@/bindings'
import { nextColor } from '@/lib/colors'
import { call } from '@/lib/ipc'
import { applyInOrder } from '@/lib/setupOrder'
import { addDays, parseDate, toDateInput } from '@/lib/time'
import { useFormat } from '@/composables/useFormat'
import { applyLocale } from '@/plugins/i18n'
import { useAccountStore } from '@/stores/account'
import { useActivitiesStore } from '@/stores/activities'
import { useSettingsStore } from '@/stores/settings'
import { useSetupStore } from '@/stores/setup'
import { useWorkStore } from '@/stores/work'
import SignInPanel from './account/SignInPanel.vue'
import CountryFields from './components/CountryFields.vue'
import { backStack } from './composables/backStack'
import { run } from './composables/toast'
import { setupShowing } from './composables/openSheets'
import { markSetupSeen, setupSeen } from './lib/setupSeen'
import { scheduleDays, scheduleHours, scheduleOn, validHours } from './lib/schedule'

const { t } = useI18n()
const work = useWorkStore()
const settings = useSettingsStore()
const activities = useActivitiesStore()
const setup = useSetupStore()
const account = useAccountStore()
const format = useFormat()

const open = ref(false)
const step = ref(0)
const STEPS = ['region', 'activities', 'account'] as const
const saving = ref(false)
watch(open, (on) => (setupShowing.value = on))
onBeforeUnmount(() => (setupShowing.value = false))

const language = ref('')
const profileId = ref('AT')
const region = ref<string | null>(null)
const week = reactive({ days: [true, true, true, true, true, false, false], hours: 8 })
const picked = ref<string[]>([])
const custom = ref('')

watch(
  [() => work.needsOnboarding, () => setup.requested],
  async ([first, again]) => {
    // A saved country means this installation is set up, whichever workspace is shown later.
    if (work.jurisdiction) markSetupSeen()
    if (open.value || (!again && (!first || setupSeen()))) return
    open.value = true
    step.value = 0
    picked.value = []
    language.value = settings.settings?.locale ?? ''
    const hours = scheduleHours(scheduleOn(work.schedules, toDateInput(Date.now())))
    week.days = hours.map((h) => h > 0)
    week.hours = hours.find((h) => h > 0) ?? 8
    profileId.value = work.jurisdiction?.profileId ?? (await commands.profileSuggest()) ?? 'AT'
    region.value = work.jurisdiction?.region ?? null
    await account.load()
  },
  { immediate: true },
)

// Android's back goes a step back.
let release: (() => void) | undefined
watch([open, step], () => {
  release?.()
  release = open.value && step.value > 0 ? backStack().push(() => step.value--) : undefined
})

const weekdays = computed(() => Array.from({ length: 7 }, (_, i) => format.weekday(addDays(parseDate('2026-06-01'), i))))
const suggestions = computed(() => {
  const taken = new Set(activities.all.map((a) => a.name.toLowerCase()))
  const names = t('activities.suggestions')
    .split(',')
    .map((n) => n.trim())
    .filter((n) => n && !taken.has(n.toLowerCase()))
  return [...new Set([...names, ...picked.value])]
})
const toggle = (name: string) => (picked.value = picked.value.includes(name) ? picked.value.filter((n) => n !== name) : [...picked.value, name])
function addCustom() {
  const name = custom.value.trim()
  if (name && !picked.value.some((n) => n.toLowerCase() === name.toLowerCase())) picked.value = [...picked.value, name]
  custom.value = ''
}

function close() {
  open.value = false
  setup.requested = false
}
const markDone = async () => {
  await call(commands.jurisdictionSet(profileId.value, region.value))
  markSetupSeen()
  await work.load()
}

async function finish() {
  saving.value = true
  const ok = await run(() =>
    applyInOrder({
      data: async () => {
        addCustom()
        const current = scheduleOn(work.schedules, toDateInput(Date.now()))
        const validFrom = `${new Date().getFullYear()}-01-01`
        const hours = week.days.map((on) => (on ? week.hours : 0))
        // Run again, an unchanged week keeps schedules that differ by day.
        const before = scheduleHours(current)
        const same = current && week.days.every((on, i) => on === before[i]! > 0) && week.hours === before.find((h) => h > 0)
        if (!same) {
          await call(
            commands.scheduleSave(work.schedules.find((s) => s.validFrom === validFrom)?.id ?? null, {
              validFrom,
              model: current?.model ?? 'flextime',
              days: scheduleDays(hours),
            }),
          )
        }
        for (const name of picked.value) {
          if (activities.all.some((a) => a.name.toLowerCase() === name.toLowerCase())) continue
          await activities.create({ name, color: nextColor(activities.all.map((a) => a.color)), archived: false })
          await activities.load()
        }
      },
      markDone,
      reloading: async () => {
        const locale = language.value || null
        if (settings.settings && locale !== (settings.settings.locale ?? null)) await settings.save({ ...settings.settings, locale })
      },
    }),
  )
  saving.value = false
  if (ok) close()
}

async function skip() {
  applyLocale(settings.settings?.locale ?? null)
  if (!work.needsOnboarding) return close()
  saving.value = true
  if (await run(markDone)) close()
  saving.value = false
}
</script>

<template>
  <div v-if="open" class="t-first" role="dialog" aria-modal="true" :aria-label="t('touch.setup.title')">
    <header class="flex items-center gap-3">
      <p class="t-mut flex-1 text-sm">{{ t('touch.setup.step', { n: step + 1, total: STEPS.length }) }}</p>
      <button type="button" class="t-mut min-h-11 px-2 font-medium" :disabled="saving" @click="skip">{{ t('setup.skip') }}</button>
    </header>

    <div class="-mx-1 min-h-0 flex-1 overflow-y-auto px-1">
      <div class="mx-auto grid max-w-md gap-5 py-3">
        <template v-if="STEPS[step] === 'region'">
          <h2 class="text-2xl leading-8 font-semibold">{{ t('touch.setup.title') }}</h2>
          <label class="block">
            <span class="t-mut mb-1 block text-sm">{{ t('settings.language') }}</span>
            <select v-model="language" class="t-input" @change="applyLocale(language || null)">
              <option value="">{{ t('settings.languageSystem') }}</option>
              <option value="en">English</option>
              <option value="de">Deutsch</option>
            </select>
          </label>
          <CountryFields v-model:profile-id="profileId" v-model:region="region" />
          <div>
            <div class="t-mut mb-2 text-sm">{{ t('setup.workWeek.workdays') }}</div>
            <div class="grid grid-cols-7 gap-0.5">
              <button
                v-for="(on, i) in week.days"
                :key="i"
                type="button"
                class="t-weekday"
                :aria-pressed="on"
                @click="week.days[i] = !on"
              >{{ weekdays[i] }}</button>
            </div>
          </div>
          <label class="block">
            <span class="t-mut mb-1 block text-sm">{{ t('setup.workWeek.hours') }}</span>
            <input v-model.number="week.hours" class="t-input" type="number" inputmode="decimal" min="0" max="24" step="0.25" />
          </label>
        </template>

        <template v-else-if="STEPS[step] === 'activities'">
          <h2 class="text-2xl leading-8 font-semibold">{{ t('setup.activities.title') }}</h2>
          <p class="t-mut">{{ t('setup.activities.description') }}</p>
          <p class="t-mut text-sm">{{ t('setup.activities.existing', activities.all.length) }}</p>
          <div class="flex flex-wrap gap-2">
            <button v-for="name in suggestions" :key="name" type="button" class="t-pick" :aria-pressed="picked.includes(name)" @click="toggle(name)">
              <Check v-if="picked.includes(name)" :size="16" /><Plus v-else :size="16" />{{ name }}
            </button>
          </div>
          <form class="flex gap-2" @submit.prevent="addCustom">
            <input v-model="custom" class="t-input min-w-0" :placeholder="t('setup.activities.placeholder')" :aria-label="t('setup.activities.placeholder')" enterkeyhint="done" />
            <button type="submit" class="t-btn t-btn-plain !min-h-13">{{ t('setup.add') }}</button>
          </form>
        </template>

        <template v-else>
          <h2 class="text-2xl leading-8 font-semibold">{{ t('setup.account.title') }}</h2>
          <p class="t-mut">{{ t('touch.setup.accountText') }}</p>
          <SignInPanel />
          <p v-if="!account.status.signedIn" class="t-card text-sm" role="note">{{ t('touch.setup.localNote') }}</p>
        </template>
      </div>
    </div>

    <footer class="mx-auto flex w-full max-w-md gap-3">
      <button v-if="step > 0" type="button" class="t-btn t-btn-plain flex-1" :disabled="saving" @click="step--">{{ t('setup.back') }}</button>
      <button v-if="step < STEPS.length - 1" type="button" class="t-btn flex-1" :disabled="!validHours(week.hours)" @click="step++">{{ t('setup.next') }}</button>
      <button v-else type="button" class="t-btn flex-1" :disabled="saving" @click="finish">{{ saving ? t('setup.saving') : t('setup.finish') }}</button>
    </footer>
  </div>
</template>

<style scoped>
.t-first {
  position: fixed;
  inset: 0 0 var(--t-kb, 0px) 0;
  z-index: 40;
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: calc(8px + var(--safe-t)) calc(20px + var(--safe-r)) calc(16px + var(--safe-b)) calc(20px + var(--safe-l));
  background: var(--t-bg);
}
.t-weekday {
  min-width: 0;
  min-height: 48px;
  border: 1px solid var(--t-bd);
  border-radius: 12px;
  font-size: 13px;
}
.t-pick {
  display: inline-flex;
  min-height: 44px;
  align-items: center;
  gap: 8px;
  padding: 0 16px;
  border: 1px solid var(--t-bd);
  border-radius: 999px;
  font-size: 14px;
}
.t-weekday[aria-pressed='true'],
.t-pick[aria-pressed='true'] {
  border-color: var(--t-pri);
  background: var(--t-pri);
  color: var(--t-onpri);
  font-weight: 600;
}
</style>
