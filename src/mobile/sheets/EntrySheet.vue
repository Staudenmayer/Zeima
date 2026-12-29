<!-- New / edit entry, on the desktop dialog's form logic (`useEntryForm`). -->
<script setup lang="ts">
import { CalendarDays } from '@lucide/vue'
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { commands, type EntryInput, type TimeEntry } from '@/bindings'
import { type EntryDraft, useEntryForm } from '@/composables/useEntryForm'
import { useFormat } from '@/composables/useFormat'
import { call } from '@/lib/ipc'
import { parseDate, rangeFromDates, toDateInput } from '@/lib/time'
import { useActivitiesStore } from '@/stores/activities'
import { useProjectsStore } from '@/stores/projects'
import { useSettingsStore } from '@/stores/settings'
import { useTasksStore } from '@/stores/tasks'
import { useTimerStore } from '@/stores/timer'
import BottomSheet from '../components/BottomSheet.vue'
import CatalogChips from '../components/CatalogChips.vue'
import ChipGroup from '../components/ChipGroup.vue'
import DatePickerSheet from '../components/DatePickerSheet.vue'
import TagChips from '../components/TagChips.vue'
import TimeStepper from '../components/TimeStepper.vue'
import { sheets } from '../composables/sheets'
import { showInvalid } from '../composables/invalidField'
import { run, toastUndo } from '../composables/toast'

const { t } = useI18n()
const format = useFormat()
const settings = useSettingsStore()
const activities = useActivitiesStore()
const projects = useProjectsStore()
const tasks = useTasksStore()
const timer = useTimerStore()

// Kept while the sheet closes, so its content does not change under the person.
const current = ref<TimeEntry | null>(null)
const day = ref<number>()
const draft = ref<EntryDraft | null>(null)
const form = useEntryForm(() => current.value, () => day.value, () => draft.value)
const open = computed({ get: () => sheets.entry !== null, set: (v) => !v && (sheets.entry = null) })
const picking = ref(false)

watch(
  () => sheets.entry,
  (s) => {
    if (!s) return
    current.value = s.entry
    day.value = s.day
    draft.value = s.draft ?? null
    form.reset()
  },
  { immediate: true },
)

const locked = computed(() => current.value?.locked ?? false)
// The chosen ones stay visible even when archived since.
const projectChips = computed(() =>
  projects.all.filter((p) => p.status !== 'archived' || p.id === form.projectId.value).map((p) => ({ value: p.id, label: p.name, color: p.color })),
)
const activityChips = computed(() =>
  activities.all.filter((a) => !a.archived || a.id === form.activityId.value).map((a) => ({ value: a.id, label: a.name })),
)
const taskChips = computed(() =>
  tasks.all
    .filter((x) => x.id === form.taskId.value || (!x.archived && x.status !== 'done' && x.projectId === form.projectId.value))
    .map((x) => ({ value: x.id, label: x.title })),
)
const taskModel = computed({ get: () => form.taskId.value, set: (id) => form.setTask(id) })
const projectModel = computed({
  get: () => form.projectId.value,
  set: (id) => {
    form.projectId.value = id
    if (form.taskId.value && tasks.byId.get(form.taskId.value)?.projectId !== id) form.taskId.value = null
  },
})

/** A start moved to or past the end takes the end along, and the other way round. */
function setTime(which: 'start' | 'end', value: string) {
  form[which].value = value
  if (!form.running.value && form.date.value === form.endDate.value && form.start.value >= form.end.value) {
    form[which === 'start' ? 'end' : 'start'].value = value
  }
}
const durationMs = computed(() => {
  const r = rangeFromDates(form.date.value, form.start.value, form.endDate.value || form.date.value, form.end.value)
  const ms = form.running.value ? timer.now - (current.value?.startAt ?? timer.now) : r.endAt - r.startAt
  return Number.isFinite(ms) ? Math.max(0, ms) : 0
})
const dateMs = computed(() => parseDate(form.date.value))

async function save() {
  // Shown beside the fields; `form.save()` would only toast them.
  if (!form.activityId.value) form.activityMissing.value = true
  if (form.activityMissing.value || form.timeInvalid.value) return void showInvalid()
  if (await form.save()) open.value = false
}

async function remove() {
  const e = current.value
  if (!e) return
  open.value = false
  const again: EntryInput = {
    activityId: e.activityId,
    projectId: e.projectId,
    taskId: e.taskId ?? null,
    startAt: e.startAt,
    endAt: e.endAt,
    tz: e.tz,
    note: e.note,
    billable: e.billable,
    tagIds: e.tagIds,
    costCenterId: e.costCenterId,
    addonFields: e.addonFields ?? null,
  }
  if (await run(() => call(commands.entryDelete(e.id)))) {
    // A running entry cannot come back as running: it is restored as ended now.
    toastUndo(t('common.deleted'), () => call(commands.entryCreate({ ...again, endAt: again.endAt ?? Date.now() })))
  }
}
</script>

<template>
  <BottomSheet v-model:open="open" :title="t(current ? 'timesheet.editEntry' : 'touch.newEntry')" :width="620">
    <p v-if="locked" class="t-mut mb-3 text-sm">{{ t('timesheet.locked') }}</p>
    <fieldset :disabled="locked" class="grid min-w-0 gap-4">
      <div>
        <div class="t-mut mb-2 text-sm">{{ t('entry.project') }}</div>
        <CatalogChips kind="projects" v-model="projectModel" clearable :label="t('entry.project')" :options="projectChips" />
      </div>
      <div>
        <div class="t-mut mb-2 text-sm">{{ t('entry.activity') }}</div>
        <CatalogChips kind="activities" v-model="form.activityId.value" :label="t('entry.activity')" :options="activityChips" :aria-invalid="form.activityMissing.value || undefined" :aria-describedby="form.activityMissing.value ? 'entry-activity-error' : undefined" />
        <p v-if="form.activityMissing.value" id="entry-activity-error" class="t-error" role="alert">{{ t('activities.required') }}</p>
      </div>
      <div v-if="taskChips.length">
        <div class="t-mut mb-2 text-sm">{{ t('entry.task') }} {{ t('common.optional') }}</div>
        <ChipGroup v-model="taskModel" clearable :label="t('entry.task')" :options="taskChips" />
      </div>
      <button type="button" class="t-input flex items-center gap-3 text-left" :aria-label="`${t('entry.date')}: ${format.day(dateMs)}`" @click="picking = true">
        <CalendarDays :size="20" class="t-mut" />
        {{ format.day(dateMs) }}
      </button>
      <!-- One under the other when a large system font needs the width. -->
      <div class="flex flex-wrap items-start gap-3 *:flex-1">
        <TimeStepper :model-value="form.start.value" :label="t('entry.start')" :disabled="locked" :error="form.running.value && form.timeInvalid.value ? t('entry.invalidTime') : ''" @update:model-value="setTime('start', $event)" />
        <TimeStepper v-if="!form.running.value" :model-value="form.end.value" :label="t('entry.end')" :disabled="locked" :error="form.timeInvalid.value ? t('entry.invalidTime') : ''" @update:model-value="setTime('end', $event)" />
      </div>
      <p class="t-mut text-sm" aria-live="polite">
        <span class="t-mono text-base font-semibold" style="color: var(--t-fg)">{{ settings.formatDuration(durationMs) }}</span>
        h
      </p>
      <TagChips v-model="form.tagIds.value" :project-id="form.projectId.value" />
      <label class="block">
        <span class="t-mut mb-1 block text-sm">{{ t('entry.note') }}</span>
        <input v-model="form.note.value" class="t-input" :placeholder="t('entry.notePlaceholder')" enterkeyhint="done" />
      </label>
      <label class="flex min-h-12 items-center justify-between">
        {{ t('entry.billable') }}
        <input v-model="form.billable.value" type="checkbox" role="switch" class="size-6" style="accent-color: var(--t-pri)" />
      </label>
    </fieldset>
    <template v-if="!locked" #footer>
      <button v-if="current" type="button" class="t-btn t-btn-danger" @click="remove">{{ t('common.delete') }}</button>
      <button type="button" class="t-btn" :disabled="form.saving.value" @click="save">{{ t(current ? 'touch.saveEntry' : 'timesheet.addEntry') }}</button>
    </template>
  </BottomSheet>
  <DatePickerSheet v-model:open="picking" :title="t('common.pickDate')" :model-value="dateMs" @update:model-value="form.date.value = toDateInput($event)" />
</template>
