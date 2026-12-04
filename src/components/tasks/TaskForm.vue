<script setup lang="ts">
import { computed } from 'vue'
import type { TaskInput } from '@/bindings'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Switch } from '@/components/ui/switch'
import { Textarea } from '@/components/ui/textarea'
import ActivitySelect from '@/components/time/ActivitySelect.vue'
import DateInput from '@/components/time/DateInput.vue'
import DurationInput from '@/components/time/DurationInput.vue'
import NoteEditor from '@/components/time/NoteEditor.vue'
import ProjectSelect from '@/components/time/ProjectSelect.vue'
import TagInput from '@/components/time/TagInput.vue'
import TagPicker from '@/components/time/TagPicker.vue'
import { STATUSES, statusColor } from '@/lib/tasks'

// The fields of a task, laid out like the timesheet's entry form: the full layout in the dialog, the compact one
// (`compact`, as in the entry popover: no labels but a few, stacked) in the board popover.
defineProps<{ edit?: boolean; compact?: boolean }>()
const form = defineModel<TaskInput>('form', { required: true })
const archivedOn = defineModel<boolean>('archived', { default: false })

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
const activityId = computed({
  get: () => form.value.activityId ?? null,
  set: (v: string | null) => (form.value.activityId = v),
})
const projectId = computed(() => form.value.projectId ?? null)
</script>

<template>
  <!-- Compact (popover): as the entry popover's form. -->
  <div v-if="compact" class="grid min-w-0 grid-cols-1 gap-2.5 text-sm [&>*]:min-w-0">
    <div class="grid grid-cols-[auto_minmax(0,1fr)] items-center gap-x-2 gap-y-1.5">
      <span class="text-xs text-muted-foreground">{{ $t('tasks.titleLabel') }}</span>
      <Input v-model="form.title" required class="min-w-0" :placeholder="$t('tasks.titlePlaceholder')" :aria-label="$t('tasks.titleLabel')" />
      <span class="text-xs text-muted-foreground">{{ $t('tasks.activity') }}</span>
      <div class="min-w-0"><ActivitySelect v-model="activityId" clearable /></div>
      <span class="text-xs text-muted-foreground">{{ $t('tasks.project') }}</span>
      <div class="min-w-0"><ProjectSelect :model-value="projectId" @update:model-value="form.projectId = $event" /></div>
      <span class="text-xs text-muted-foreground">{{ $t('tasks.status') }}</span>
      <Select v-model="form.status">
        <SelectTrigger class="w-full min-w-0" :aria-label="$t('tasks.status')">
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
      <span class="text-xs text-muted-foreground">{{ $t('tasks.dueDate') }}</span>
      <DateInput v-model="due" class="min-w-0" :aria-label="$t('tasks.dueDate')" />
      <span class="text-xs text-muted-foreground">{{ $t('tasks.estimate') }}</span>
      <DurationInput v-model="estimate" class="min-w-0" :aria-label="$t('tasks.estimate')" />
    </div>
    <TagPicker v-model="tagIds" :project-id="projectId" />
    <Textarea v-model="note" :placeholder="$t('entry.notePlaceholder')" rows="2" class="min-h-14 text-sm" />
    <label v-if="edit" class="flex items-center gap-2 text-xs">
      <Switch v-model="archivedOn" />
      {{ $t('tasks.archived') }}
    </label>
  </div>

  <!-- Full (dialog): the rows of the entry form; its form is a flex column, so the note takes the rest. -->
  <template v-else>
    <div class="grid gap-2">
      <Label for="task-title">{{ $t('tasks.titleLabel') }}</Label>
      <Input id="task-title" v-model="form.title" required autofocus :placeholder="$t('tasks.titlePlaceholder')" />
    </div>
    <div class="grid grid-cols-4 gap-3 phone:grid-cols-2">
      <div class="col-span-2 grid gap-2">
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
    <div class="grid grid-cols-2 items-start gap-3 phone:grid-cols-1">
      <div class="grid gap-2">
        <Label>{{ $t('tasks.activity') }} <span class="font-normal text-muted-foreground">{{ $t('common.optional') }}</span></Label>
        <ActivitySelect v-model="activityId" clearable />
      </div>
      <div class="grid gap-2">
        <Label>{{ $t('tasks.project') }} <span class="font-normal text-muted-foreground">{{ $t('common.optional') }}</span></Label>
        <ProjectSelect :model-value="projectId" @update:model-value="form.projectId = $event" />
      </div>
    </div>
    <div class="grid grid-cols-4 items-end gap-3 phone:grid-cols-2">
      <div class="col-span-2 grid gap-2">
        <Label>{{ $t('tasks.tags') }} <span class="font-normal text-muted-foreground">{{ $t('common.optional') }}</span></Label>
        <TagInput v-model="tagIds" :project-id="projectId" />
      </div>
      <label v-if="edit" class="flex h-9 items-center gap-2 text-sm" :title="$t('tasks.archivedHint')">
        <Switch v-model="archivedOn" />
        {{ $t('tasks.archived') }}
      </label>
    </div>
    <p v-if="edit" class="-mt-2 text-xs text-muted-foreground">{{ $t('tasks.archivedHint') }}</p>
    <div class="flex min-h-32 flex-1 flex-col gap-2">
      <Label for="task-note">{{ $t('tasks.note') }}</Label>
      <NoteEditor id="task-note" v-model="note" :placeholder="$t('entry.notePlaceholder')" fill min-height="4rem" />
    </div>
  </template>
</template>
