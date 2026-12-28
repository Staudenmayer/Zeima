<!-- Create and edit a task. -->
<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import type { TaskItem, TaskStatus } from '@/bindings'
import { useTaskForm } from '@/composables/useTaskForm'
import { AppError, errorMessage } from '@/lib/ipc'
import { STATUSES } from '@/lib/tasks'
import { hoursToMinutes, minutesToHours } from '@/lib/time'
import { useActivitiesStore } from '@/stores/activities'
import { useProjectsStore } from '@/stores/projects'
import { useSettingsStore } from '@/stores/settings'
import { useTagsStore } from '@/stores/tags'
import { useTasksStore } from '@/stores/tasks'
import BottomSheet from '../components/BottomSheet.vue'
import CatalogChips from '../components/CatalogChips.vue'
import ChipGroup from '../components/ChipGroup.vue'
import ConfirmSheet from '../components/ConfirmSheet.vue'
import DateField from '../components/DateField.vue'
import ToggleRow from '../components/ToggleRow.vue'
import { showInvalid } from '../composables/invalidField'

const open = defineModel<boolean>('open', { required: true })
const props = defineProps<{ task: TaskItem | null; status?: TaskStatus }>()
const { t } = useI18n()
const activities = useActivitiesStore()
const projects = useProjectsStore()
const settings = useSettingsStore()
const tags = useTagsStore()
const tasks = useTasksStore()
const { form, archivedOn, reset, save: saveForm } = useTaskForm(
  () => props.task,
  () => ({ status: props.status }),
  { keepOnFailure: true },
)

const estimate = ref('')
const saving = ref(false)
const error = ref('')
const confirming = ref(false)
const titleMissing = ref(false)
const titleError = computed(() => titleMissing.value && !form.value.title.trim())
/** The backend refused the activity (in progress needs one). */
const activityError = ref('')
watch(() => [form.value.activityId, form.value.status], () => (activityError.value = ''))

watch(
  open,
  (on) => {
    if (!on) return
    reset()
    error.value = ''
    activityError.value = ''
    titleMissing.value = false
    const m = form.value.estimateMinutes
    estimate.value = m ? minutesToHours(m, settings.durationFormat, settings.decimalComma) : ''
  },
  { immediate: true },
)

const estimateMinutes = computed(() => (estimate.value.trim() ? hoursToMinutes(estimate.value, settings.durationFormat) : 0))
const estimateBad = computed(() => estimateMinutes.value === null || estimateMinutes.value < 0)
// As the number keypad can type it: no colon.
const estimateExample = computed(() => {
  const example = settings.durationFormat === 'hm' ? '2.30' : '2.5'
  return settings.decimalComma ? example.replace('.', ',') : example
})
const usableTags = computed(() => tags.usableFor(form.value.projectId ?? null))
function toggleTag(id: string) {
  const ids = form.value.tagIds ?? []
  form.value.tagIds = ids.includes(id) ? ids.filter((x) => x !== id) : [...ids, id]
}

async function attempt(action: () => Promise<boolean>) {
  saving.value = true
  error.value = ''
  activityError.value = ''
  try {
    // `false`: cancelled in the timer conflict sheet; the form stays.
    if (await action()) open.value = false
  } catch (err) {
    if (err instanceof AppError && err.field === 'activityId') {
      activityError.value = errorMessage(err)
      void showInvalid()
    } else error.value = errorMessage(err)
  }
  saving.value = false
}
function save() {
  titleMissing.value = !form.value.title.trim()
  if (titleMissing.value || estimateBad.value) return void showInvalid()
  form.value.estimateMinutes = estimateMinutes.value || null
  void attempt(saveForm)
}
const remove = () => attempt(async () => (await tasks.remove(props.task!.id), true))
</script>

<template>
  <BottomSheet v-model:open="open" :title="task ? t('tasks.edit') : t('tasks.new')" :width="560" :error="error">
    <form class="grid gap-4" @submit.prevent="save">
      <label class="block">
        <span class="t-mut mb-1 block text-sm">{{ t('tasks.titleLabel') }}</span>
        <input v-model="form.title" class="t-input" :placeholder="t('tasks.titlePlaceholder')" enterkeyhint="done" :aria-invalid="titleError" :aria-describedby="titleError ? 'task-title-error' : undefined" />
        <span v-if="titleError" id="task-title-error" class="t-error block" role="alert">{{ t('touch.meeting.titleRequired') }}</span>
      </label>
      <div>
        <div class="t-mut mb-2 text-sm">{{ t('tasks.project') }}</div>
        <CatalogChips kind="projects"
          :model-value="form.projectId ?? null"
          clearable
          :label="t('tasks.project')"
          :options="projects.active.map((p) => ({ value: p.id, label: p.name, color: p.color }))"
          @update:model-value="form.projectId = $event"
        />
      </div>
      <div>
        <div class="t-mut mb-2 text-sm">{{ t('tasks.activity') }}</div>
        <CatalogChips kind="activities"
          :model-value="form.activityId ?? null"
          clearable
          :label="t('tasks.activity')"
          :options="activities.active.map((a) => ({ value: a.id, label: a.name }))"
          :aria-invalid="activityError ? true : undefined"
          :aria-describedby="activityError ? 'task-activity-error' : undefined"
          @update:model-value="form.activityId = $event"
        />
        <p v-if="activityError" id="task-activity-error" class="t-error" role="alert">{{ activityError }}</p>
      </div>
      <div>
        <div class="t-mut mb-2 text-sm">{{ t('tasks.status') }}</div>
        <ChipGroup v-model="form.status" :label="t('tasks.status')" :options="STATUSES.map((s) => ({ value: s.value, label: t(`tasks.statuses.${s.value}`), color: s.color }))" />
      </div>
      <div class="grid grid-cols-2 items-start gap-3 max-[420px]:grid-cols-1">
        <DateField v-model="form.dueDate" :label="t('tasks.dueDate')" clearable />
        <label class="block min-w-0">
          <span class="t-mut mb-1 block text-sm">{{ t('tasks.estimate') }}</span>
          <input v-model="estimate" class="t-input t-mono" inputmode="decimal" :placeholder="estimateExample" :aria-invalid="estimateBad" :aria-describedby="estimateBad ? 'task-estimate-error' : undefined" />
          <span v-if="estimateBad" id="task-estimate-error" class="t-error block" role="alert">{{ t('touch.tasks.estimateInvalid', { example: estimateExample }) }}</span>
        </label>
      </div>
      <div v-if="usableTags.length">
        <div class="t-mut mb-2 text-sm">{{ t('tasks.tags') }}</div>
        <div class="flex flex-wrap gap-2">
          <button
            v-for="x in usableTags"
            :key="x.id"
            type="button"
            class="flex min-h-11 items-center gap-2 rounded-full border px-4 text-sm"
            :style="{ borderColor: form.tagIds?.includes(x.id) ? 'var(--t-pri)' : 'var(--t-bd)', background: form.tagIds?.includes(x.id) ? 'var(--t-tint)' : 'transparent' }"
            :aria-pressed="form.tagIds?.includes(x.id) ?? false"
            @click="toggleTag(x.id)"
          >
            <span class="t-dot" :style="{ background: x.color }" />{{ x.name }}
          </button>
        </div>
      </div>
      <label class="block">
        <span class="t-mut mb-1 block text-sm">{{ t('tasks.note') }}</span>
        <textarea v-model="form.note" class="t-input !min-h-24 py-3" rows="3" :placeholder="t('entry.notePlaceholder')" />
      </label>
      <ToggleRow v-if="task" v-model="archivedOn" :label="t('tasks.archived')" :hint="t('tasks.archivedHint')" />
    </form>
    <template #footer>
      <button v-if="task" type="button" class="t-btn t-btn-danger" :disabled="saving" @click="confirming = true">{{ t('common.delete') }}</button>
      <button type="button" class="t-btn" :disabled="saving" @click="save">{{ t('common.save') }}</button>
    </template>
  </BottomSheet>
  <ConfirmSheet v-model:open="confirming" :title="t('tasks.deleteConfirm', { title: task?.title ?? '' })" :confirm-label="t('common.delete')" danger @confirm="remove" />
</template>
