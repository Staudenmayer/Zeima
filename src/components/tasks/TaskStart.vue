<script setup lang="ts">
import { computed } from 'vue'
import { Pause, Play, Square } from '@lucide/vue'
import { toast } from 'vue-sonner'
import { useI18n } from 'vue-i18n'
import type { TaskItem } from '@/bindings'
import { Button } from '@/components/ui/button'
import { errorMessage } from '@/lib/ipc'
import { timerTaskId } from '@/lib/tasks'
import { useTasksStore } from '@/stores/tasks'
import { useTimerStore } from '@/stores/timer'

// Putting the task in progress starts (or resumes) the timer on it; on the task in progress the button pauses it.
// Starting needs an activity: without one the same message as everywhere else asks for it.
const props = defineProps<{ task: TaskItem; compact?: boolean }>()
const { t } = useI18n()
const tasks = useTasksStore()
const timer = useTimerStore()
// The timer (running or paused) is on this task, whatever its status says: a status-only move has none.
const tracked = computed(() => timerTaskId(timer.state) === props.task.id)

async function stop() {
  try {
    await timer.stop()
  } catch (err) {
    toast.error(errorMessage(err))
  }
}

async function click() {
  const pausing = props.task.status === 'progress'
  if (!pausing && !props.task.activityId) {
    toast.error(t('activities.required'))
    return
  }
  try {
    await tasks.setStatusAsking(props.task.id, pausing ? 'paused' : 'progress')
  } catch (err) {
    toast.error(errorMessage(err))
  }
}
</script>

<template>
  <span v-if="task.status !== 'done'" class="flex shrink-0 items-center gap-1">
    <Button
      v-if="tracked"
      size="icon"
      variant="outline"
      :class="compact ? 'size-7 shrink-0' : 'size-8 shrink-0'"
      :title="$t('tasks.stopTimer')"
      :aria-label="$t('tasks.stopTimer')"
      @click.stop="stop"
    ><Square /></Button>
    <Button
      size="icon"
      variant="outline"
      :class="compact ? 'size-7 shrink-0' : 'size-8 shrink-0'"
      :title="task.status === 'progress' ? $t('timer.pause') : $t('tasks.start')"
      :aria-label="task.status === 'progress' ? $t('timer.pause') : $t('tasks.start')"
      @click.stop="click"
    ><Pause v-if="task.status === 'progress'" /><Play v-else /></Button>
  </span>
</template>
