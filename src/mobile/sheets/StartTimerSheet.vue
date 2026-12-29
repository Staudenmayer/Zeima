<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useActivitiesStore } from '@/stores/activities'
import { useProjectsStore } from '@/stores/projects'
import { useTasksStore } from '@/stores/tasks'
import BottomSheet from '../components/BottomSheet.vue'
import CatalogChips from '../components/CatalogChips.vue'
import ChipGroup from '../components/ChipGroup.vue'
import { showInvalid } from '../composables/invalidField'
import { sheets } from '../composables/sheets'
import { useTimerActions } from '../composables/useTimerActions'
import { useTouchNav } from '../composables/useTouchNav'

const { t } = useI18n()
const activities = useActivitiesStore()
const projects = useProjectsStore()
const tasks = useTasksStore()
const { start } = useTimerActions()
const { goTo } = useTouchNav()

const projectId = ref<string | null>(null)
const activityId = ref<string | null>(null)
const taskId = ref<string | null>(null)
const missing = ref(false)
const busy = ref(false)
const open = computed({ get: () => sheets.start !== null, set: (v) => !v && (sheets.start = null) })

watch(
  () => sheets.start,
  (s) => {
    if (!s) return
    const task = s.preset.taskId ? tasks.byId.get(s.preset.taskId) : undefined
    projectId.value = s.preset.projectId ?? task?.projectId ?? null
    activityId.value = s.preset.activityId ?? task?.activityId ?? null
    taskId.value = task?.id ?? null
    missing.value = false
  },
  { immediate: true },
)
watch(projectId, (id) => {
  if (taskId.value && tasks.byId.get(taskId.value)?.projectId !== id) taskId.value = null
})
const projectTasks = computed(() =>
  tasks.all.filter((x) => !x.archived && x.status !== 'done' && x.projectId === projectId.value).map((x) => ({ value: x.id, label: x.title })),
)

async function submit() {
  if (!activityId.value) {
    missing.value = true
    return void showInvalid()
  }
  busy.value = true
  const ok = await start({ activityId: activityId.value, projectId: projectId.value, taskId: taskId.value })
  busy.value = false
  if (!ok) return
  open.value = false
  await goTo('/')
}
</script>

<template>
  <BottomSheet v-model:open="open" :title="t('touch.startTimer')" :width="560">
    <div class="grid gap-4">
      <div>
        <div class="t-mut mb-2 text-sm">{{ t('entry.project') }}</div>
        <CatalogChips kind="projects" v-model="projectId" clearable :label="t('entry.project')" :options="projects.active.map((p) => ({ value: p.id, label: p.name, color: p.color }))" />
      </div>
      <div>
        <div class="t-mut mb-2 text-sm">{{ t('entry.activity') }}</div>
        <CatalogChips kind="activities" v-model="activityId" :label="t('entry.activity')" :options="activities.active.map((a) => ({ value: a.id, label: a.name }))" :aria-invalid="(missing && !activityId) || undefined" :aria-describedby="missing && !activityId ? 'start-activity-error' : undefined" />
        <p v-if="missing && !activityId" id="start-activity-error" class="t-error" role="alert">{{ t('activities.required') }}</p>
      </div>
      <div v-if="projectTasks.length">
        <div class="t-mut mb-2 text-sm">{{ t('entry.task') }} {{ t('common.optional') }}</div>
        <ChipGroup v-model="taskId" clearable :label="t('entry.task')" :options="projectTasks" />
      </div>
    </div>
    <template #footer>
      <button type="button" class="t-btn" :disabled="busy" @click="submit">{{ t('touch.startTimer') }}</button>
    </template>
  </BottomSheet>
</template>
