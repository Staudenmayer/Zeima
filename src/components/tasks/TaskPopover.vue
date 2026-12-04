<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { Maximize2, Trash2 } from '@lucide/vue'
import { toast } from 'vue-sonner'
import type { TaskItem } from '@/bindings'
import ConfirmDialog from '@/components/time/ConfirmDialog.vue'
import { Button } from '@/components/ui/button'
import { Popover, PopoverAnchor, PopoverContent } from '@/components/ui/popover'
import { useTaskForm } from '@/composables/useTaskForm'
import type { Anchor } from '@/lib/anchor'
import { errorMessage } from '@/lib/ipc'
import { useTasksStore } from '@/stores/tasks'
import TaskForm from './TaskForm.vue'

// Compact editor next to a board card, like the timesheet's entry popover (same placement, width and
// styling). Unlike that one it saves with a button (Enter also saves): a status change may ask what to do with
// a running timer, which does not fit an autosave. Esc, an outside click or Cancel close it without saving.
const props = defineProps<{
  task: TaskItem | null
  /** Where the popover is placed (next to the clicked card). */
  reference: Anchor | null
}>()
const open = defineModel<boolean>('open', { required: true })
const emit = defineEmits<{ more: [task: TaskItem] }>()

const tasks = useTasksStore()
const { form, archivedOn, reset, save: saveForm } = useTaskForm(() => props.task)
const saving = ref(false)
const error = ref('')
const confirmOpen = ref(false)
/** Reopened after a cancelled conflict: the form keeps what was typed. */
let keepForm = false

watch(
  [open, () => props.task?.id],
  ([isOpen]) => {
    if (!isOpen) return
    error.value = ''
    if (keepForm) keepForm = false
    else reset()
  },
  { immediate: true },
)

/** Kept inside the board, so it never covers the sidebar. */
const boundary = computed(() => props.reference?.contextElement.closest('[data-task-board]') ?? null)

/** Pressing the card itself (to drag it) keeps it open. */
function keepOpenOnCard(event: CustomEvent<{ originalEvent: Event }>) {
  const target = event.detail.originalEvent.target
  if (target instanceof Node && props.reference?.contextElement.contains(target)) event.preventDefault()
}

async function save() {
  if (saving.value) return
  saving.value = true
  error.value = ''
  // The conflict dialog is modal: the popover steps aside while it is open, and returns if it is cancelled.
  open.value = false
  try {
    if (!(await saveForm())) {
      keepForm = true
      open.value = true
    }
  } catch (err) {
    keepForm = true
    error.value = errorMessage(err)
    open.value = true
  } finally {
    saving.value = false
  }
}

async function remove() {
  try {
    await tasks.remove(props.task!.id)
  } catch (err) {
    toast.error(errorMessage(err))
  }
}

function more() {
  const t = props.task
  open.value = false
  if (t) emit('more', t)
}
</script>

<template>
  <Popover v-model:open="open">
    <PopoverAnchor :reference="reference ?? undefined" />
    <PopoverContent
      v-if="task"
      side="right"
      align="start"
      :side-offset="6"
      :collision-padding="8"
      :collision-boundary="boundary"
      class="max-h-(--reka-popover-content-available-height) w-80 overflow-x-hidden overflow-y-auto p-3"
      @open-auto-focus.prevent
      @interact-outside="keepOpenOnCard"
    >
      <form class="grid min-w-0 grid-cols-1 gap-2.5 text-sm [&>*]:min-w-0" @submit.prevent="save">
        <div class="flex items-center gap-1">
          <div class="min-w-0 flex-1 text-xs text-muted-foreground"><div class="truncate">{{ $t('tasks.edit') }}</div></div>
          <Button type="button" size="icon" variant="ghost" class="size-7" :title="$t('common.delete')" :aria-label="$t('common.delete')" @click="open = false; confirmOpen = true"><Trash2 /></Button>
          <Button type="button" size="icon" variant="ghost" class="size-7" :title="$t('timesheet.allFields')" :aria-label="$t('timesheet.allFields')" @click="more"><Maximize2 /></Button>
        </div>
        <TaskForm v-model:form="form" v-model:archived="archivedOn" edit compact />
        <p v-if="error" class="text-xs text-destructive" role="alert">{{ error }}</p>
        <div class="flex justify-end gap-2">
          <Button type="button" size="sm" variant="outline" @click="open = false">{{ $t('common.cancel') }}</Button>
          <Button type="submit" size="sm" :disabled="saving">{{ $t('common.save') }}</Button>
        </div>
      </form>
    </PopoverContent>
  </Popover>
  <ConfirmDialog v-model:open="confirmOpen" :title="$t('tasks.deleteConfirm', { title: task?.title ?? '' })" @confirm="remove" />
</template>
