<script setup lang="ts">
import { Pause, Play } from '@lucide/vue'
import { toast } from 'vue-sonner'
import { useI18n } from 'vue-i18n'
import type { TaskItem } from '@/bindings'
import { Button } from '@/components/ui/button'
import { errorMessage } from '@/lib/ipc'
import { useTasksStore } from '@/stores/tasks'

// Putting the task in progress starts (or resumes) the timer on it; on the task in progress the button pauses it.
// Starting needs an activity: without one the same message as everywhere else asks for it.
const props = defineProps<{ task: TaskItem }>()
const { t } = useI18n()
const tasks = useTasksStore()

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
  <Button
    v-if="task.status !== 'done'"
    size="icon"
    variant="outline"
    class="size-8 shrink-0"
    :title="task.status === 'progress' ? $t('timer.pause') : $t('tasks.start')"
    :aria-label="task.status === 'progress' ? $t('timer.pause') : $t('tasks.start')"
    @click.stop="click"
  ><Pause v-if="task.status === 'progress'" /><Play v-else /></Button>
</template>
