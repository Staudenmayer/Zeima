<!-- A task: on phone with a status pill, on the tablet's board with buttons to move it a column. -->
<script setup lang="ts">
import { ChevronLeft, ChevronRight, Pause, Play } from '@lucide/vue'
import { computed } from 'vue'
import type { TaskItem } from '@/bindings'
import { statusColor } from '@/lib/tasks'
import { useProjectsStore } from '@/stores/projects'
import { useTaskActions } from '../composables/useTaskActions'
import { neighbour, nextStatus } from '../lib/taskView'
import TaskDue from './TaskDue.vue'

const props = defineProps<{ task: TaskItem; board?: boolean }>()
const emit = defineEmits<{ open: [] }>()
const projects = useProjectsStore()
const { tracked, setStatus, toggleTimer } = useTaskActions()
const project = computed(() => (props.task.projectId ? projects.byId.get(props.task.projectId) : undefined))
const move = (by: -1 | 1) => void setStatus(props.task, neighbour(props.task.status, by)!)
</script>

<template>
  <article class="t-task" :class="{ 't-task-board': board }">
    <div class="min-w-0 flex-1">
      <button type="button" class="t-task-open" @click="emit('open')">
        <span class="block font-medium break-words">{{ task.title }}</span>
      </button>
      <!-- Phone: project and status in one row, as in the design. -->
      <div class="flex min-w-0 flex-wrap items-center gap-x-2.5">
        <button type="button" class="t-mut t-task-project" tabindex="-1" @click="emit('open')">
          <span class="t-dot !size-2" :style="{ background: project?.color ?? 'var(--t-bd)' }" />
          <span class="truncate">{{ project?.name ?? $t('common.noProject') }}</span>
        </button>
        <button
          v-if="!board"
          type="button"
          class="t-pill"
          :style="{ '--c': statusColor(task.status) }"
          :aria-label="$t('touch.tasks.changeStatus', { status: $t(`tasks.statuses.${task.status}`) })"
          @click="setStatus(task, nextStatus(task.status))"
        >
          <span>{{ $t(`tasks.statuses.${task.status}`) }}</span>
        </button>
        <TaskDue :task="task" />
      </div>
    </div>
    <div :class="board ? 'mt-2 flex items-center justify-between' : 'flex-none'">
      <div v-if="board" class="flex">
        <button type="button" class="t-icon-btn t-move" :disabled="!neighbour(task.status, -1)" :aria-label="$t('tasks.moveBack')" @click="move(-1)">
          <ChevronLeft :size="18" />
        </button>
        <button type="button" class="t-icon-btn t-move" :disabled="!neighbour(task.status, 1)" :aria-label="$t('tasks.moveForward')" @click="move(1)">
          <ChevronRight :size="18" />
        </button>
      </div>
      <button
        type="button"
        class="t-play"
        :class="{ '!size-11': board }"
        :aria-label="$t(tracked(task) ? 'touch.tasks.pauseFor' : 'touch.tasks.startFor', { title: task.title })"
        @click="toggleTimer(task)"
      >
        <Pause v-if="tracked(task)" :size="20" fill="currentColor" />
        <Play v-else :size="20" fill="currentColor" />
      </button>
    </div>
  </article>
</template>

<style scoped>
.t-task {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 4px 14px;
  border: 1px solid var(--t-bd);
  border-radius: 16px;
  background: var(--t-bg);
}
.t-task-board {
  display: block;
  padding: 6px;
  border-radius: 14px;
}
.t-task-board .t-task-open,
.t-task-board .t-task-project {
  padding: 0 4px;
}
.t-task-open {
  display: block;
  width: 100%;
  min-height: 44px;
  padding-top: 6px;
  text-align: left;
}
.t-task-project {
  display: flex;
  min-width: 44px;
  max-width: 100%;
  min-height: 44px;
  align-items: center;
  gap: 6px;
  font-size: 13px;
  text-align: left;
}
/* A 44px target around a 32px pill. */
.t-pill {
  display: inline-flex;
  min-height: 44px;
  align-items: center;
}
.t-pill span {
  display: inline-flex;
  height: 32px;
  align-items: center;
  padding: 0 12px;
  border: 1px solid var(--c);
  border-radius: 99px;
  font-size: 13px;
  font-weight: 500;
  color: color-mix(in srgb, var(--c) 65%, var(--t-fg));
}
.t-play {
  display: grid;
  flex: none;
  place-items: center;
  width: 52px;
  height: 52px;
  border-radius: 99px;
  background: var(--t-pri);
  color: var(--t-onpri);
}
.t-move {
  border: 1px solid var(--t-bd);
  border-radius: 12px;
}
.t-move + .t-move {
  margin-left: 2px;
}
.t-move:disabled {
  opacity: 0.35;
}
</style>
