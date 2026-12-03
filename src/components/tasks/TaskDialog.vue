<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import type { TaskInput, TaskItem, TaskStatus } from '@/bindings'
import { Button } from '@/components/ui/button'
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import ActivityLabel from '@/components/time/ActivityLabel.vue'
import ConfirmDialog from '@/components/time/ConfirmDialog.vue'
import DateInput from '@/components/time/DateInput.vue'
import DurationInput from '@/components/time/DurationInput.vue'
import NoteEditor from '@/components/time/NoteEditor.vue'
import ProjectSelect from '@/components/time/ProjectSelect.vue'
import TagPicker from '@/components/time/TagPicker.vue'
import { toast } from 'vue-sonner'
import { errorMessage } from '@/lib/ipc'
import { STATUSES, statusColor } from '@/lib/tasks'
import { useActivitiesStore } from '@/stores/activities'
import { taskToInput, useTasksStore } from '@/stores/tasks'

const props = defineProps<{
  /** Task to edit; `null` creates a new one. */
  task: TaskItem | null
  /** Preselected for a new task. */
  presetProjectId?: string | null
  presetStatus?: TaskStatus
}>()
const open = defineModel<boolean>('open', { required: true })

const tasks = useTasksStore()
const activities = useActivitiesStore()

const empty = (): TaskInput => ({ title: '', projectId: null, activityId: null, status: 'todo', dueDate: null, estimateMinutes: null, assigneeIds: [], tagIds: [], note: '' })
const form = ref<TaskInput>(empty())
const saving = ref(false)
const error = ref('')
const confirmOpen = ref(false)

watch(open, (isOpen) => {
  if (!isOpen) return
  error.value = ''
  form.value = props.task
    ? taskToInput(props.task)
    : { ...empty(), projectId: props.presetProjectId ?? null, status: props.presetStatus ?? 'todo' }
})

// The date and duration fields speak `''` / `null` for "none".
const due = computed({
  get: () => form.value.dueDate ?? '',
  set: (v: string) => (form.value.dueDate = v || null),
})
const estimate = computed({
  get: () => form.value.estimateMinutes ?? null,
  set: (v: number | null) => (form.value.estimateMinutes = v && v > 0 ? v : null),
})

const tagIds = computed({
  get: () => form.value.tagIds ?? [],
  set: (v: string[]) => (form.value.tagIds = v),
})

const note = computed({
  get: () => form.value.note ?? '',
  set: (v: string) => (form.value.note = v),
})

// Select items cannot have an empty value.
const NONE = '__none__'
const activity = computed({
  get: () => form.value.activityId ?? NONE,
  set: (v: string) => (form.value.activityId = v === NONE ? null : v),
})
const activityOptions = computed(() => activities.all.filter((a) => !a.archived || a.id === form.value.activityId))

/** A change the person cancelled in the timer conflict dialog: the form stays open. */
const CANCELLED = Symbol('cancelled')

async function run(action: () => Promise<unknown>) {
  saving.value = true
  error.value = ''
  try {
    if ((await action()) === CANCELLED) return
    open.value = false
  } catch (err) {
    error.value = errorMessage(err)
  } finally {
    saving.value = false
  }
}

const save = () =>
  run(async () => {
    const input = { ...form.value, title: form.value.title.trim() }
    if (props.task) return (await tasks.updateAsking(props.task.id, input)) ? undefined : CANCELLED
    // In progress means tracking: create the task first, so a refused start (no activity) cannot lose or duplicate it.
    const created = await tasks.create({ ...input, status: input.status === 'progress' ? 'todo' : input.status })
    if (input.status === 'progress') {
      try {
        await tasks.setStatusAsking(created.id, 'progress')
      } catch (err) {
        toast.error(errorMessage(err))
      }
    }
  })
const remove = () => run(() => tasks.remove(props.task!.id))
</script>

<template>
  <Dialog v-model:open="open">
    <DialogContent :aria-describedby="undefined" class="sm:max-w-lg">
      <DialogHeader>
        <DialogTitle>{{ task ? $t('tasks.edit') : $t('tasks.new') }}</DialogTitle>
      </DialogHeader>
      <form class="grid gap-4" @submit.prevent="save">
        <div class="grid gap-2">
          <Label for="task-title">{{ $t('tasks.titleLabel') }}</Label>
          <Input id="task-title" v-model="form.title" required autofocus :placeholder="$t('tasks.titlePlaceholder')" />
        </div>
        <div class="grid grid-cols-2 gap-3 phone:grid-cols-1">
          <div class="grid gap-2">
            <Label>{{ $t('tasks.project') }}</Label>
            <ProjectSelect :model-value="form.projectId ?? null" @update:model-value="form.projectId = $event" />
          </div>
          <div class="grid gap-2">
            <Label>{{ $t('tasks.activity') }}</Label>
            <Select v-model="activity">
              <SelectTrigger class="w-full min-w-0">
                <SelectValue>
                  <ActivityLabel :activity="form.activityId ? activities.byId.get(form.activityId) : null" />
                </SelectValue>
              </SelectTrigger>
              <SelectContent>
                <SelectItem :value="NONE"><ActivityLabel :activity="null" /></SelectItem>
                <SelectItem v-for="a in activityOptions" :key="a.id" :value="a.id"><ActivityLabel :activity="a" /></SelectItem>
              </SelectContent>
            </Select>
          </div>
        </div>
        <div class="grid grid-cols-3 gap-3 phone:grid-cols-1">
          <div class="grid gap-2">
            <Label>{{ $t('tasks.status') }}</Label>
            <Select v-model="form.status">
              <SelectTrigger class="w-full min-w-0">
                <SelectValue>
                  <span class="inline-flex items-center gap-2">
                    <span class="size-2 rounded-full" :style="{ backgroundColor: statusColor(form.status) }" />
                    {{ $t(`tasks.statuses.${form.status}`) }}
                  </span>
                </SelectValue>
              </SelectTrigger>
              <SelectContent>
                <SelectItem v-for="s in STATUSES" :key="s.value" :value="s.value">
                  <span class="inline-flex items-center gap-2">
                    <span class="size-2 rounded-full" :style="{ backgroundColor: s.color }" />
                    {{ $t(`tasks.statuses.${s.value}`) }}
                  </span>
                </SelectItem>
              </SelectContent>
            </Select>
          </div>
          <div class="grid gap-2">
            <Label for="task-due">{{ $t('tasks.dueDate') }}</Label>
            <DateInput id="task-due" v-model="due" />
          </div>
          <div class="grid gap-2">
            <Label for="task-estimate">{{ $t('tasks.estimate') }}</Label>
            <DurationInput id="task-estimate" v-model="estimate" />
          </div>
        </div>
        <div class="grid gap-2">
          <Label>{{ $t('tasks.tags') }}</Label>
          <TagPicker v-model="tagIds" :project-id="form.projectId ?? null" />
        </div>
        <div class="grid gap-2">
          <Label for="task-note">{{ $t('tasks.note') }}</Label>
          <NoteEditor id="task-note" v-model="note" :placeholder="$t('entry.notePlaceholder')" min-height="4rem" />
        </div>
        <p v-if="error" class="text-sm text-destructive" role="alert">{{ error }}</p>
        <DialogFooter>
          <Button v-if="task" type="button" variant="outline" class="text-destructive sm:mr-auto" :disabled="saving" @click="confirmOpen = true">{{ $t('common.delete') }}</Button>
          <Button type="button" variant="outline" @click="open = false">{{ $t('common.cancel') }}</Button>
          <Button type="submit" :disabled="saving">{{ $t('common.save') }}</Button>
        </DialogFooter>
      </form>
    </DialogContent>
  </Dialog>
  <ConfirmDialog v-model:open="confirmOpen" :title="$t('tasks.deleteConfirm', { title: task?.title ?? '' })" @confirm="remove" />
</template>
