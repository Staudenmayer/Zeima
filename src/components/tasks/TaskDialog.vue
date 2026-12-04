<script setup lang="ts">
import { ref, watch } from 'vue'
import { X } from '@lucide/vue'
import type { TaskItem, TaskStatus } from '@/bindings'
import { Button } from '@/components/ui/button'
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import ConfirmDialog from '@/components/time/ConfirmDialog.vue'
import { useTaskForm } from '@/composables/useTaskForm'
import { errorMessage } from '@/lib/ipc'
import { useTasksStore } from '@/stores/tasks'
import TaskForm from './TaskForm.vue'

const props = defineProps<{
  /** Task to edit; `null` creates a new one. */
  task: TaskItem | null
  /** Preselected for a new task. */
  presetProjectId?: string | null
  presetStatus?: TaskStatus
}>()
const open = defineModel<boolean>('open', { required: true })

const tasks = useTasksStore()
const { form, archivedOn, reset, save: saveForm } = useTaskForm(
  () => props.task,
  () => ({ projectId: props.presetProjectId, status: props.presetStatus }),
)
const saving = ref(false)
const error = ref('')
const confirmOpen = ref(false)

watch(open, (isOpen) => {
  if (!isOpen) return
  error.value = ''
  reset()
})

async function run(action: () => Promise<boolean | void>) {
  saving.value = true
  error.value = ''
  try {
    // `false`: cancelled in the timer conflict dialog; the form stays open.
    if ((await action()) === false) return
    open.value = false
  } catch (err) {
    error.value = errorMessage(err)
  } finally {
    saving.value = false
  }
}

const save = () => run(saveForm)
const remove = () => run(async () => void (await tasks.remove(props.task!.id)))
</script>

<template>
  <Dialog v-model:open="open">
    <DialogContent :aria-describedby="undefined" :show-close-button="false" class="flex flex-col overflow-hidden sm:max-w-6xl" style="height: min(50rem, 97vh); max-height: min(50rem, 97vh)">
      <DialogHeader class="flex-row items-center gap-1">
        <DialogTitle class="min-w-0 flex-1 truncate">{{ task ? $t('tasks.edit') : $t('tasks.new') }}</DialogTitle>
        <Button type="button" size="icon" variant="ghost" class="size-7" :title="$t('common.close')" :aria-label="$t('common.close')" @click="open = false"><X /></Button>
      </DialogHeader>
      <div class="relative min-h-0 flex-1">
        <form class="flex h-full flex-col gap-4 overflow-y-auto px-1 -mx-1" @submit.prevent="save">
          <TaskForm v-model:form="form" v-model:archived="archivedOn" :edit="!!task" />
          <p v-if="error" class="text-sm text-destructive" role="alert">{{ error }}</p>
          <DialogFooter class="mt-auto">
            <Button v-if="task" type="button" variant="outline" class="text-destructive sm:mr-auto" :disabled="saving" @click="confirmOpen = true">{{ $t('common.delete') }}</Button>
            <Button type="button" variant="outline" @click="open = false">{{ $t('common.cancel') }}</Button>
            <Button type="submit" :disabled="saving">{{ $t('common.save') }}</Button>
          </DialogFooter>
        </form>
      </div>
    </DialogContent>
  </Dialog>
  <ConfirmDialog v-model:open="confirmOpen" :title="$t('tasks.deleteConfirm', { title: task?.title ?? '' })" @confirm="remove" />
</template>
