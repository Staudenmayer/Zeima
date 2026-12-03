<script setup lang="ts">
import { useStorage } from '@vueuse/core'
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { toast } from 'vue-sonner'
import { Plus } from '@lucide/vue'
import type { TaskItem, TaskStatus } from '@/bindings'
import { Button } from '@/components/ui/button'
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs'
import TableToolbar from '@/components/time/TableToolbar.vue'
import { useTableSearch } from '@/composables/useTableSearch'
import MultiFilter, { type FilterOption } from '@/components/time/MultiFilter.vue'
import PageHeader from '@/components/time/PageHeader.vue'
import TaskBoard from '@/components/tasks/TaskBoard.vue'
import TaskDialog from '@/components/tasks/TaskDialog.vue'
import TaskTimerConflictDialog from '@/components/tasks/TaskTimerConflictDialog.vue'
import TaskList from '@/components/tasks/TaskList.vue'
import { errorMessage } from '@/lib/ipc'
import { STATUSES, counts, matchesProjects, matchesStatuses, statusColor } from '@/lib/tasks'
import { useProjectsStore } from '@/stores/projects'
import { useTasksStore } from '@/stores/tasks'

definePage({ meta: { titleKey: 'nav.tasks', fill: true } })

const { t } = useI18n()
const tasks = useTasksStore()
const projects = useProjectsStore()

// The view and the filters are remembered.
const view = useStorage<'list' | 'board'>('tasks.view', 'list')
const projectFilter = useStorage<(string | null)[]>('tasks.projectFilter', [])
const statusFilter = useStorage<(string | null)[]>('tasks.statusFilter', [])

const projectOptions = computed<FilterOption[]>(() => [
  ...projects.all.map((p) => ({ value: p.id, label: p.name, color: p.color })),
  { value: null, label: t('common.noProject') },
])
const statusOptions = computed<FilterOption[]>(() =>
  STATUSES.map((s) => ({ value: s.value, label: t(`tasks.statuses.${s.value}`), color: statusColor(s.value) })),
)

/** The project-filtered set: what the board shows, and what the counts are of. */
const inProjects = computed(() => tasks.all.filter((x) => matchesProjects(x, projectFilter.value)))
const summary = computed(() => counts(inProjects.value))
const { search, matches, searching } = useTableSearch<TaskItem>([], (x) => [
  x.title,
  x.note,
  x.projectId ? projects.byId.get(x.projectId)?.name : t('common.noProject'),
])
/** What the board shows: the project filter and the search. */
const boardItems = computed(() => inProjects.value.filter(matches))
const listed = computed(() => boardItems.value.filter((x) => matchesStatuses(x, statusFilter.value)))
const hasFilter = computed(() => searching.value || projectFilter.value.length > 0 || (view.value === 'list' && statusFilter.value.length > 0))
function clearFilter() {
  search.value = ''
  projectFilter.value = []
  statusFilter.value = []
}

const dialogOpen = ref(false)
const editing = ref<TaskItem | null>(null)
const presetStatus = ref<TaskStatus>('todo')
const presetProject = ref<string | null>(null)

function openTask(task: TaskItem | null, status: TaskStatus = 'todo') {
  editing.value = task
  presetStatus.value = status
  // Exactly one project filter selected: new tasks start in it.
  const only = projectFilter.value.length === 1 ? projectFilter.value[0] : null
  presetProject.value = only ?? null
  dialogOpen.value = true
}
const fail = (err: unknown) => toast.error(errorMessage(err))
</script>

<template>
  <PageHeader :title="$t('nav.tasks')">
    <template #default>
      <Button @click="openTask(null)"><Plus /> {{ $t('tasks.new') }}</Button>
    </template>
  </PageHeader>
  <p class="-mt-4 mb-4 text-sm text-muted-foreground">{{ $t('tasks.summary', { open: summary.open, done: summary.done }) }}</p>

  <TableToolbar v-model="search" :active="hasFilter" @clear="clearFilter">
    <Tabs v-model="view">
      <TabsList>
        <TabsTrigger value="list">{{ $t('tasks.list') }}</TabsTrigger>
        <TabsTrigger value="board">{{ $t('tasks.board') }}</TabsTrigger>
      </TabsList>
    </Tabs>
    <MultiFilter v-model="projectFilter" :label="$t('tasks.project')" :options="projectOptions" />
    <MultiFilter v-if="view === 'list'" v-model="statusFilter" :label="$t('tasks.status')" :options="statusOptions" />
  </TableToolbar>

  <TaskList v-if="view === 'list'" :items="listed" @open="openTask" @error="fail" />
  <div v-else class="min-h-0 flex-1">
    <TaskBoard :items="boardItems" @open="openTask" @add="(s) => openTask(null, s)" @error="fail" />
  </div>

  <TaskTimerConflictDialog />
  <TaskDialog v-model:open="dialogOpen" :task="editing" :preset-project-id="presetProject" :preset-status="presetStatus" />
</template>
