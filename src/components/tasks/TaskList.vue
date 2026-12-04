<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { Archive, ArchiveRestore, ChevronDown, ListChecks, Trash2, X } from '@lucide/vue'
import { useI18n } from 'vue-i18n'
import { toast } from 'vue-sonner'
import type { TaskItem, TaskStatus } from '@/bindings'
import EmptyState from '@/components/time/EmptyState.vue'
import SortHead from '@/components/time/SortHead.vue'
import { useSort } from '@/composables/useSort'
import { sortForList } from '@/lib/tasks'
import { useTasksStore } from '@/stores/tasks'
import TaskToggle from './TaskToggle.vue'
import { Button } from '@/components/ui/button'
import { Checkbox } from '@/components/ui/checkbox'
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuTrigger } from '@/components/ui/dropdown-menu'
import ConfirmDialog from '@/components/time/ConfirmDialog.vue'
import { errorMessage } from '@/lib/ipc'
import { selectionState, withSelected } from '@/lib/selection'
import { BULK_STATUSES } from '@/lib/tasks'
import TaskDue from './TaskDue.vue'
import TaskStart from './TaskStart.vue'
import TaskStatusBadge from './TaskStatusBadge.vue'
import ActivityLabel from '@/components/time/ActivityLabel.vue'
import ProjectDot from '@/components/time/ProjectDot.vue'
import TagList from '@/components/time/TagList.vue'
import { useActivitiesStore } from '@/stores/activities'
import { useTagsStore } from '@/stores/tags'
import { useProjectsStore } from '@/stores/projects'
import TaskTracked from './TaskTracked.vue'

// The table is the timesheet's: a bordered scroll container, a plain table, sortable headers. Without a sort the
// order is status, then due date.
const props = defineProps<{ items: TaskItem[] }>()
const emit = defineEmits<{ open: [task: TaskItem]; error: [err: unknown] }>()

const { t } = useI18n()
const tasks = useTasksStore()
const projects = useProjectsStore()
const activities = useActivitiesStore()
const tags = useTagsStore()
/** All tag names, for the tooltip of a cell that clips them. */
const tagNames = (t: TaskItem) => t.tagIds.map((id) => tags.byId.get(id)?.name).filter(Boolean).join(', ')
const STATUS_ORDER = { todo: 0, progress: 1, paused: 2, done: 3 }
const { sort, apply } = useSort<TaskItem>(null, {
  task: (t) => t.title,
  activity: (t) => (t.activityId ? activities.byId.get(t.activityId)?.name : null),
  project: (t) => (t.projectId ? projects.byId.get(t.projectId)?.name : null),
  note: (t) => t.note,
  status: (t) => STATUS_ORDER[t.status],
  due: (t) => t.dueDate,
  tracked: (t) => t.trackedSecs,
})
const rows = computed(() => (sort.key ? apply(props.items) : sortForList(props.items)))

// Selection and bulk actions, as in the timesheet.
const selected = ref(new Set<string>())
const rowIds = computed(() => rows.value.map((r) => r.id))
/** Selected tasks still shown. */
const selectedTasks = computed(() => rows.value.filter((r) => selected.value.has(r.id)))
// Other tasks shown (filters, search) start over.
watch(() => [...props.items.map((i) => i.id)].sort().join(), () => (selected.value = new Set()))
const setSelected = (ids: string[], on: boolean) => (selected.value = withSelected(selected.value, ids, on))

async function bulkStatus(status: TaskStatus) {
  let changed = 0
  try {
    for (const task of selectedTasks.value) {
      await tasks.setStatus(task.id, status)
      changed++
    }
  } catch (err) {
    toast.error(errorMessage(err))
  }
  if (changed) toast.success(t('tasks.bulk.updated', changed))
  selected.value = new Set()
}

async function bulkArchive(archived: boolean) {
  let changed = 0
  try {
    for (const task of selectedTasks.value) {
      await tasks.setArchived(task, archived)
      changed++
    }
  } catch (err) {
    toast.error(errorMessage(err))
  }
  if (changed) toast.success(t('tasks.bulk.updated', changed))
  selected.value = new Set()
}
const anyArchived = computed(() => selectedTasks.value.some((x) => x.archived))

const deleteOpen = ref(false)
async function bulkDelete() {
  let deleted = 0
  let kept = 0
  for (const task of selectedTasks.value) {
    try {
      await tasks.remove(task.id)
      deleted++
    } catch {
      kept++
    }
  }
  if (deleted) toast.success(t('tasks.bulk.deleted', deleted))
  if (kept) toast.warning(t('tasks.bulk.kept', kept))
  selected.value = new Set()
}

async function toggle(task: TaskItem) {
  try {
    await tasks.toggleDone(task)
  } catch (err) {
    emit('error', err)
  }
}
</script>

<template>
  <EmptyState v-if="rows.length === 0" :icon="ListChecks" :text="$t('tasks.empty')" />
  <div v-else class="mb-16 overflow-x-auto rounded-lg border">
    <table class="w-full min-w-[1160px] table-fixed text-sm">
      <colgroup>
        <col class="w-8" /><col /><col class="w-[9%]" /><col class="w-[10%]" /><col class="w-[14%]" /><col class="w-[12%]" />
        <col class="w-[120px]" /><col class="w-[80px]" /><col class="w-[164px]" /><col class="w-[76px]" />
      </colgroup>
      <thead class="text-left text-xs text-muted-foreground">
        <tr class="border-b">
          <th class="w-8 py-2 pr-0 pl-3">
            <Checkbox
              class="flex"
              :model-value="selectionState(rowIds, selected)"
              :aria-label="$t('timesheet.bulk.selectAll')"
              @update:model-value="setSelected(rowIds, $event === true)"
            />
          </th>
          <SortHead :sort="sort" column="task" class="px-3 py-2 font-medium">{{ $t('tasks.task') }}</SortHead>
          <SortHead :sort="sort" column="activity" class="px-3 py-2 font-medium">{{ $t('entry.activity') }}</SortHead>
          <SortHead :sort="sort" column="project" class="px-3 py-2 font-medium">{{ $t('entry.project') }}</SortHead>
          <th class="px-3 py-2 font-medium">{{ $t('entry.tags') }}</th>
          <SortHead :sort="sort" column="note" class="px-3 py-2 font-medium">{{ $t('entry.note') }}</SortHead>
          <SortHead :sort="sort" column="status" class="px-3 py-2 font-medium">{{ $t('tasks.status') }}</SortHead>
          <SortHead :sort="sort" column="due" class="px-3 py-2 font-medium">{{ $t('tasks.due') }}</SortHead>
          <SortHead :sort="sort" column="tracked" class="px-3 py-2 font-medium">{{ $t('tasks.tracked') }}</SortHead>
          <th class="px-1 py-2"><span class="sr-only">{{ $t('tasks.start') }}</span></th>
        </tr>
      </thead>
      <tbody>
        <tr v-for="task in rows" :key="task.id" class="group cursor-pointer border-b last:border-b-0 hover:bg-muted/30" :class="selected.has(task.id) ? 'bg-muted/50' : ''" @click="emit('open', task)">
          <td class="w-8 py-1.5 pr-0 pl-3" @click.stop>
            <Checkbox
              class="flex"
              :model-value="selected.has(task.id)"
              :aria-label="$t('tasks.bulk.select')"
              @update:model-value="setSelected([task.id], $event === true)"
            />
          </td>
          <td class="px-3 py-1.5" :title="task.title">
            <div class="flex min-w-0 items-center gap-2">
              <TaskToggle :done="task.status === 'done'" @toggle="toggle(task)" />
              <span class="truncate font-medium" :class="task.status === 'done' ? 'text-muted-foreground line-through' : ''">{{ task.title }}</span>
            </div>
          </td>
          <td class="truncate px-3 py-1.5" :title="activities.byId.get(task.activityId ?? '')?.name">
            <ActivityLabel :activity="task.activityId ? activities.byId.get(task.activityId) : null" />
          </td>
          <td class="truncate px-3 py-1.5" :title="projects.byId.get(task.projectId ?? '')?.name">
            <ProjectDot :project="task.projectId ? projects.byId.get(task.projectId) : null" show-alias />
          </td>
          <td class="overflow-hidden whitespace-nowrap px-3 py-1.5" :title="tagNames(task)"><TagList :ids="task.tagIds" /></td>
          <td class="truncate px-3 py-1.5 text-muted-foreground" :title="task.note">{{ task.note }}</td>
          <td class="px-3 py-1.5"><TaskStatusBadge :status="task.status" /></td>
          <td class="whitespace-nowrap px-3 py-1.5"><TaskDue :task="task" /></td>
          <td class="px-3 py-1.5"><TaskTracked :task="task" inline /></td>
          <td class="px-1 py-0.5" @click.stop><div class="flex justify-end"><TaskStart :task="task" compact /></div></td>
        </tr>
      </tbody>
    </table>
  </div>
  <!-- Bulk actions: float at the bottom of the page (as in the timesheet). -->
  <div v-if="rows.length" class="pointer-events-none sticky bottom-6 z-20 mt-auto h-0">
    <Transition
      enter-from-class="translate-y-2 opacity-0"
      leave-to-class="translate-y-2 opacity-0"
      enter-active-class="transition duration-150"
      leave-active-class="transition duration-150"
    >
      <div
        v-if="selectedTasks.length"
        class="pointer-events-auto absolute bottom-0 left-1/2 flex w-max max-w-full -translate-x-1/2 flex-wrap items-center gap-2 rounded-lg border bg-background px-3 py-2 text-sm shadow-lg"
      >
        <span class="font-medium">{{ $t('timesheet.bulk.selected', selectedTasks.length) }}</span>
        <div class="flex flex-wrap items-center gap-2">
          <DropdownMenu>
            <DropdownMenuTrigger as-child>
              <Button size="sm" variant="outline">{{ $t('tasks.bulk.setStatus') }} <ChevronDown /></Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              <DropdownMenuItem v-for="s in BULK_STATUSES" :key="s.value" @select="bulkStatus(s.value)">
                <span class="size-2 rounded-full" :style="{ backgroundColor: s.color }" />{{ $t(`tasks.statuses.${s.value}`) }}
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
          <Button size="sm" variant="outline" @click="bulkArchive(true)"><Archive /> {{ $t('tasks.bulk.archive') }}</Button>
          <Button v-if="anyArchived" size="sm" variant="outline" @click="bulkArchive(false)"><ArchiveRestore /> {{ $t('tasks.bulk.unarchive') }}</Button>
          <Button size="sm" variant="outline" class="text-destructive" @click="deleteOpen = true"><Trash2 /> {{ $t('common.delete') }}</Button>
          <Button size="icon" variant="ghost" class="size-7" :title="$t('timesheet.bulk.clear')" :aria-label="$t('timesheet.bulk.clear')" @click="selected = new Set()">
            <X />
          </Button>
        </div>
      </div>
    </Transition>
  </div>
  <ConfirmDialog v-model:open="deleteOpen" :title="$t('tasks.bulk.deleteConfirm', { n: selectedTasks.length })" @confirm="bulkDelete" />
</template>
