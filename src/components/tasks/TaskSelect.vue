<script setup lang="ts">
import { computed } from 'vue'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { entryTaskOptions } from '@/lib/tasks'
import { useProjectsStore } from '@/stores/projects'
import { useTasksStore } from '@/stores/tasks'

// The task of an entry: tasks of the project (all without one); done ones only while linked. A task that is gone
// shows as none.
const props = defineProps<{ projectId: string | null }>()
const model = defineModel<string | null>({ required: true })

const NONE = '__none__'
const tasks = useTasksStore()
const projects = useProjectsStore()
const current = computed(() => (model.value ? (tasks.byId.get(model.value) ?? null) : null))
const options = computed(() => entryTaskOptions(tasks.all, props.projectId, current.value?.id ?? null))
const value = computed({
  get: () => current.value?.id ?? NONE,
  set: (v: string) => (model.value = v === NONE ? null : v),
})
const dot = (projectId: string | null) => (projectId ? projects.byId.get(projectId)?.color : undefined)
</script>

<template>
  <Select v-model="value">
    <SelectTrigger class="w-full min-w-0">
      <SelectValue>
        <span v-if="current" class="inline-flex min-w-0 items-center gap-2">
          <span class="size-2.5 shrink-0 rounded-full" :class="dot(current.projectId) ? '' : 'border border-dashed border-muted-foreground'" :style="{ backgroundColor: dot(current.projectId) }" />
          <span class="truncate">{{ current.title }}</span>
        </span>
        <span v-else class="text-muted-foreground">{{ $t('entry.noTask') }}</span>
      </SelectValue>
    </SelectTrigger>
    <SelectContent>
      <SelectItem :value="NONE"><span class="text-muted-foreground">{{ $t('entry.noTask') }}</span></SelectItem>
      <SelectItem v-for="t in options" :key="t.id" :value="t.id">
        <span class="inline-flex min-w-0 items-center gap-2">
          <span class="size-2.5 shrink-0 rounded-full" :class="dot(t.projectId) ? '' : 'border border-dashed border-muted-foreground'" :style="{ backgroundColor: dot(t.projectId) }" />
          <span class="truncate">{{ t.title }}</span>
        </span>
      </SelectItem>
    </SelectContent>
  </Select>
</template>
