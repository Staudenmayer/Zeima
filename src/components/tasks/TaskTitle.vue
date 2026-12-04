<script setup lang="ts">
import { computed } from 'vue'
import { Archive } from '@lucide/vue'
import type { TaskItem } from '@/bindings'
import { useProjectsStore } from '@/stores/projects'
import { useTagsStore } from '@/stores/tags'
import TagList from '@/components/time/TagList.vue'

// Title (opens the editor) and the muted line under it: project and tags.
const props = defineProps<{ task: TaskItem }>()
const emit = defineEmits<{ open: [] }>()

const projects = useProjectsStore()
const tags = useTagsStore()
const project = computed(() => (props.task.projectId ? projects.byId.get(props.task.projectId) : undefined))
const hasTags = computed(() => props.task.tagIds.some((id) => tags.byId.has(id)))
</script>

<template>
  <div class="min-w-0">
    <button
      type="button"
      class="block max-w-full cursor-pointer truncate text-left font-medium hover:underline"
      :class="task.status === 'done' ? 'text-muted-foreground line-through' : ''"
      @click="emit('open')"
    >{{ task.title }}</button>
    <div v-if="project || hasTags || task.archived" class="mt-0.5 flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 text-xs text-muted-foreground">
      <span v-if="project" class="inline-flex min-w-0 items-center gap-1.5">
        <span class="size-2 shrink-0 rounded-full" :style="{ backgroundColor: project.color }" />
        <span class="truncate">{{ project.name }}</span>
      </span>
      <TagList v-if="hasTags" :ids="task.tagIds" />
      <span v-if="task.archived" class="inline-flex items-center gap-1"><Archive class="size-3" />{{ $t('tasks.archived') }}</span>
    </div>
  </div>
</template>
