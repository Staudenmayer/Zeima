<!-- Country, target hours per weekday, vacation and breaks. Read only in an organization, which keeps these. -->
<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { toast } from 'vue-sonner'
import { commands } from '@/bindings'
import { useFormat } from '@/composables/useFormat'
import { call } from '@/lib/ipc'
import { addDays, parseDate, toDateInput } from '@/lib/time'
import { useWorkStore } from '@/stores/work'
import { useWorkspaceStore } from '@/stores/workspace'
import CountryFields from '../components/CountryFields.vue'
import LoadState from '../components/LoadState.vue'
import ToggleRow from '../components/ToggleRow.vue'
import { run } from '../composables/toast'
import { useLoad } from '../composables/useLoad'
import { scheduleDays, scheduleHours, scheduleOn, validHours } from '../lib/schedule'

const { t } = useI18n()
const work = useWorkStore()
const workspaces = useWorkspaceStore()
const format = useFormat()
const readOnly = computed(() => workspaces.inOrg)

const profileId = ref('AT')
const region = ref<string | null>(null)
const hours = ref<number[]>([])
const vacation = ref<number | string>('')
const deductBreaks = ref(true)
const saving = ref(false)
const current = computed(() => scheduleOn(work.schedules, toDateInput(Date.now())))

const { loading, error, load } = useLoad(async () => {
  await work.load()
  profileId.value = work.jurisdiction?.profileId ?? (await commands.profileSuggest()) ?? 'AT'
  region.value = work.jurisdiction?.region ?? null
})
void load()
watch(current, (s) => (hours.value = scheduleHours(s)), { immediate: true })
watch(
  () => work.settings,
  (s) => {
    vacation.value = s?.vacationDaysPerYear ?? ''
    deductBreaks.value = s?.deductBreaks ?? true
  },
  { immediate: true },
)

// Monday 1 June 2026, to name the weekdays.
const weekdays = computed(() => Array.from({ length: 7 }, (_, i) => format.weekday(addDays(parseDate('2026-06-01'), i))))
const valid = computed(() => hours.value.every(validHours))

async function save() {
  saving.value = true
  const ok = await run(async () => {
    await call(commands.jurisdictionSet(profileId.value, region.value))
    if (!readOnly.value) {
      const s = current.value
      await call(
        commands.scheduleSave(s?.id ?? null, {
          validFrom: s?.validFrom ?? `${new Date().getFullYear()}-01-01`,
          model: s?.model ?? 'flextime',
          days: scheduleDays(hours.value, s?.days),
        }),
      )
      if (work.settings) {
        await call(
          commands.workSettingsSet({ ...work.settings, vacationDaysPerYear: vacation.value === '' ? null : Number(vacation.value), deductBreaks: deductBreaks.value }),
        )
      }
    }
    await work.load()
  })
  saving.value = false
  if (ok) toast.success(t('common.saved'))
}
</script>

<template>
  <LoadState :loading="loading" :error="error" @retry="load">
    <form class="grid gap-5" @submit.prevent="save">
      <section class="grid gap-3">
        <h3 class="t-h2">{{ t('work.country') }}</h3>
        <CountryFields v-model:profile-id="profileId" v-model:region="region" />
        <p class="t-mut text-[13px] leading-5">{{ t('work.countryHint') }}</p>
      </section>

      <section class="grid gap-2">
        <h3 class="t-h2">{{ t('work.schedules') }}</h3>
        <p v-if="readOnly" class="t-mut text-sm">{{ t('work.managedBy') }}</p>
        <label v-for="(_, i) in hours" :key="i" class="flex min-h-12 items-center gap-3">
          <span class="flex-1">{{ weekdays[i] }}</span>
          <input v-model.number="hours[i]" class="t-input t-mono !w-28 text-right" type="number" inputmode="decimal" min="0" max="24" step="0.25" :disabled="readOnly" />
          <span class="t-mut" aria-hidden="true">h</span>
        </label>
      </section>

      <section class="grid gap-3">
        <label class="block">
          <span class="t-mut mb-1 block text-sm">{{ t('work.vacationDays') }}</span>
          <input v-model="vacation" class="t-input" type="number" inputmode="decimal" min="0" max="366" step="0.5" :disabled="readOnly" />
        </label>
        <ToggleRow v-model="deductBreaks" :label="t('work.deductBreaks')" :hint="t('work.deductBreaksHint')" :disabled="readOnly" />
      </section>

      <button type="submit" class="t-btn" :disabled="saving || !valid">{{ t('common.save') }}</button>
    </form>
  </LoadState>
</template>
