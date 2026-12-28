<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useActivitiesStore } from '@/stores/activities'
import { useProjectsStore } from '@/stores/projects'
import BottomSheet from '../components/BottomSheet.vue'
import CatalogChips from '../components/CatalogChips.vue'
import { showInvalid } from '../composables/invalidField'
import { sheets } from '../composables/sheets'
import { toastUndo } from '../composables/toast'
import { useTemplates } from '../composables/useTemplates'
import type { Template } from '../lib/templates'

const { t } = useI18n()
const activities = useActivitiesStore()
const projects = useProjectsStore()
const { save, remove } = useTemplates()

const current = ref<Template | null>(null)
const projectId = ref<string | null>(null)
const activityId = ref<string | null>(null)
const missing = ref(false)
const open = computed({ get: () => sheets.template !== null, set: (v) => !v && (sheets.template = null) })

watch(
  () => sheets.template,
  (s) => {
    if (!s) return
    current.value = s.template
    projectId.value = s.template?.projectId ?? null
    activityId.value = s.template?.activityId ?? null
    missing.value = false
  },
  { immediate: true },
)

function submit() {
  if (!activityId.value) {
    missing.value = true
    return void showInvalid()
  }
  save({ id: current.value?.id ?? crypto.randomUUID(), activityId: activityId.value, projectId: projectId.value })
  open.value = false
}
function drop() {
  const old = current.value!
  remove(old.id)
  open.value = false
  toastUndo(t('common.deleted'), () => save(old))
}
</script>

<template>
  <BottomSheet v-model:open="open" :title="t(current ? 'touch.editTemplate' : 'touch.newTemplate')">
    <div class="grid gap-4">
      <div>
        <div class="t-mut mb-2 text-sm">{{ t('entry.project') }}</div>
        <CatalogChips kind="projects" v-model="projectId" clearable :label="t('entry.project')" :options="projects.active.map((p) => ({ value: p.id, label: p.name, color: p.color }))" />
      </div>
      <div>
        <div class="t-mut mb-2 text-sm">{{ t('entry.activity') }}</div>
        <CatalogChips kind="activities" v-model="activityId" :label="t('entry.activity')" :options="activities.active.map((a) => ({ value: a.id, label: a.name }))" :aria-invalid="(missing && !activityId) || undefined" :aria-describedby="missing && !activityId ? 'template-activity-error' : undefined" />
        <p v-if="missing && !activityId" id="template-activity-error" class="t-error" role="alert">{{ t('activities.required') }}</p>
      </div>
    </div>
    <template #footer>
      <button v-if="current" type="button" class="t-btn t-btn-danger" @click="drop">{{ t('common.delete') }}</button>
      <button type="button" class="t-btn" @click="submit">{{ t('touch.saveTemplate') }}</button>
    </template>
  </BottomSheet>
</template>
