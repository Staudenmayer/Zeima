<!-- New and edit absence, validated like the desktop's dialog. -->
<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { commands, type Absence } from '@/bindings'
import { call, errorMessage } from '@/lib/ipc'
import { toDateInput } from '@/lib/time'
import { useWorkStore } from '@/stores/work'
import BottomSheet from '../components/BottomSheet.vue'
import ChipGroup from '../components/ChipGroup.vue'
import ConfirmSheet from '../components/ConfirmSheet.vue'
import DateField from '../components/DateField.vue'
import SegmentedControl from '../components/SegmentedControl.vue'
import TimeStepper from '../components/TimeStepper.vue'
import ToggleRow from '../components/ToggleRow.vue'
import { showInvalid } from '../composables/invalidField'
import { run } from '../composables/toast'
import { DEFAULT_TIMES, absenceForm, absenceInput, absenceProblem, timeError } from '../lib/absenceForm'

const open = defineModel<boolean>('open', { required: true })
const props = defineProps<{ absence: Absence | null }>()
const { t } = useI18n()
const work = useWorkStore()

const form = ref(absenceForm(null, '', toDateInput(Date.now())))
const saving = ref(false)
const error = ref('')
const confirming = ref(false)
/** A save was refused: the problems that do not show while filling in appear too. */
const refused = ref(false)

watch(
  open,
  (on) => {
    if (!on) return
    form.value = absenceForm(props.absence, work.absenceTypes[0]?.id ?? '', toDateInput(Date.now()))
    error.value = ''
    refused.value = false
  },
  { immediate: true },
)
watch(
  () => form.value.startDate,
  (start) => {
    if (form.value.endDate < start) form.value.endDate = start
  },
)
// Types can arrive with a sync while the sheet is open.
watch(
  () => work.absenceTypes[0]?.id,
  (id) => id && !form.value.typeId && (form.value.typeId = id),
)
const fullDay = computed({
  get: () => form.value.fullDay,
  // Each side starts afresh: no half day with times, no times with a whole day.
  set: (on) => Object.assign(form.value, { fullDay: on, half: 'none', startTime: DEFAULT_TIMES.start, endTime: DEFAULT_TIMES.end }),
})
// The date fields are never cleared here.
const startDate = computed({ get: () => form.value.startDate, set: (v) => v && (form.value.startDate = v) })
const endDate = computed({ get: () => form.value.endDate, set: (v) => v && (form.value.endDate = v) })
const wrong = computed(() => timeError(form.value))
const typeError = computed(() => refused.value && !form.value.typeId)

async function save() {
  if (absenceProblem(form.value)) {
    refused.value = true
    return void showInvalid()
  }
  saving.value = true
  error.value = ''
  try {
    await call(commands.absenceSave(props.absence?.id ?? null, absenceInput(form.value)))
    open.value = false
  } catch (err) {
    error.value = errorMessage(err)
  }
  saving.value = false
}
async function remove() {
  if (await run(() => call(commands.absenceDelete(props.absence!.id)))) open.value = false
}
</script>

<template>
  <BottomSheet v-model:open="open" :title="absence ? t('absences.edit') : t('absences.add')" :error="error">
    <form class="grid gap-4" @submit.prevent="save">
      <div v-if="absence && absence.status !== 'approved'" class="t-card !p-3 text-sm" role="status" :style="absence.status === 'rejected' ? { borderColor: 'var(--t-danger)' } : {}">
        <p class="font-semibold">{{ t(`absences.status.${absence.status}`) }}</p>
        <p v-if="absence.status === 'rejected'" class="t-mut">
          {{ absence.decisionNote ? t('absences.rejectedWhy', { reason: absence.decisionNote }) : t('absences.rejectedNoReason') }}
        </p>
      </div>
      <p v-if="!work.absenceTypes.length" class="t-card text-sm" role="note">{{ t('touch.form.noAbsenceTypes') }}</p>
      <div v-else>
        <div class="t-mut mb-2 text-sm">{{ t('absences.type') }}</div>
        <ChipGroup v-model="form.typeId" :label="t('absences.type')" :options="work.absenceTypes.map((x) => ({ value: x.id, label: work.absenceTypeName(x), color: x.color }))" :aria-invalid="typeError || undefined" :aria-describedby="typeError ? 'absence-type-error' : undefined" />
        <p v-if="typeError" id="absence-type-error" class="t-error" role="alert">{{ t('touch.form.typeRequired') }}</p>
      </div>
      <ToggleRow v-model="fullDay" :label="t('absences.fullDay')" />
      <div class="grid grid-cols-2 items-start gap-3 max-[420px]:grid-cols-1">
        <DateField v-model="startDate" :label="t('absences.from')" />
        <DateField v-model="endDate" :label="t('absences.to')" :error="form.endDate < form.startDate ? t('touch.form.endBeforeStart') : ''" />
      </div>
      <div v-if="!form.fullDay" class="grid grid-cols-2 items-start gap-3 max-[420px]:grid-cols-1">
        <TimeStepper v-model="form.startTime" :label="t('absences.startTime')" />
        <TimeStepper v-model="form.endTime" :label="t('absences.endTime')" :error="wrong ? t(`absences.errors.${wrong}`) : ''" />
      </div>
      <div v-if="form.fullDay && form.startDate === form.endDate">
        <div class="t-mut mb-1 text-sm">{{ t('absences.halfDay') }}</div>
        <SegmentedControl v-model="form.half" :label="t('absences.halfDay')" :options="(['none', 'am', 'pm'] as const).map((h) => ({ value: h, label: t(`absences.halfDays.${h}`) }))" />
      </div>
      <label class="block">
        <span class="t-mut mb-1 block text-sm">{{ t('entry.note') }}</span>
        <textarea v-model="form.note" class="t-input !min-h-20 py-3" rows="2" />
      </label>
    </form>
    <template #footer>
      <button v-if="absence" type="button" class="t-btn t-btn-danger" @click="confirming = true">{{ t('common.delete') }}</button>
      <button type="button" class="t-btn" :disabled="saving || (!form.typeId && !work.absenceTypes.length)" @click="save">{{ t('common.save') }}</button>
    </template>
  </BottomSheet>
  <ConfirmSheet v-model:open="confirming" :title="t('absences.deleteConfirm')" :confirm-label="t('common.delete')" danger @confirm="remove" />
</template>
