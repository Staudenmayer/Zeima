<!-- Phone: status chips and cards. Tablet: a board with the four columns. -->
<script setup lang="ts">
import { Plus } from '@lucide/vue'
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import type { TaskItem } from '@/bindings'
import { STATUSES, sortForBoard, sortForList } from '@/lib/tasks'
import { useTasksStore } from '@/stores/tasks'
import ChipGroup from '../components/ChipGroup.vue'
import EmptyState from '../components/EmptyState.vue'
import FabButton from '../components/FabButton.vue'
import LoadState from '../components/LoadState.vue'
import TaskCard from '../components/TaskCard.vue'
import ToggleRow from '../components/ToggleRow.vue'
import { useIsTablet } from '../composables/useLayout'
import { useLoad } from '../composables/useLoad'
import { chipCounts, type TaskChip } from '../lib/taskView'
import TaskSheet from '../sheets/TaskSheet.vue'

const { t } = useI18n()
const tablet = useIsTablet()
const tasks = useTasksStore()
const { loading, error, load } = useLoad(() => tasks.load())
void load()

const filter = ref<TaskChip>('all')
const showArchived = ref(false)
const hasArchived = computed(() => tasks.all.some((x) => x.archived))
const visible = computed(() => tasks.all.filter((x) => showArchived.value || !x.archived))
const counts = computed(() => chipCounts(visible.value))
const chips = computed(() => [
  { value: 'all' as const, label: t('touch.tasks.all'), count: counts.value.all },
  ...STATUSES.map((s) => ({ value: s.value, label: t(`tasks.statuses.${s.value}`), count: counts.value[s.value] })),
])
const listed = computed(() => sortForList(visible.value.filter((x) => filter.value === 'all' || x.status === filter.value)))
const columns = computed(() => STATUSES.map((s) => ({ ...s, items: sortForBoard(visible.value.filter((x) => x.status === s.value)) })))

const open = ref(false)
const editing = ref<TaskItem | null>(null)
function show(task: TaskItem | null) {
  editing.value = task
  open.value = true
}
</script>

<template>
  <div class="grid grid-cols-[minmax(0,1fr)] gap-3">
    <LoadState :loading="loading && !tasks.all.length" :error="error" @retry="load">
      <template v-if="!tablet">
        <ChipGroup v-model="filter" scroll :label="t('tasks.status')" :options="chips" />
        <ul v-if="listed.length" class="grid gap-3">
          <li v-for="x in listed" :key="x.id"><TaskCard :task="x" @open="show(x)" /></li>
        </ul>
        <EmptyState v-else :text="t(visible.length ? 'tasks.nothingHere' : 'touch.tasks.empty')" />
      </template>
      <div v-else class="t-board">
        <section v-for="c in columns" :key="c.value" class="t-col" :aria-label="t(`tasks.statuses.${c.value}`)">
          <h2 class="flex items-center gap-2 px-1.5 py-1 text-sm font-semibold">
            <span class="t-dot !size-2" :style="{ background: c.color }" />
            <span class="min-w-0 flex-1 truncate">{{ t(`tasks.statuses.${c.value}`) }}</span>
            <span class="t-mut">{{ c.items.length }}</span>
          </h2>
          <p v-if="!c.items.length" class="t-mut py-4 text-center text-[13px]">{{ t('tasks.nothingHere') }}</p>
          <TaskCard v-for="x in c.items" :key="x.id" :task="x" board @open="show(x)" />
        </section>
      </div>
      <ToggleRow v-if="hasArchived" v-model="showArchived" :label="t('tasks.showArchived')" />
    </LoadState>
    <FabButton :icon="Plus" :label="t('tasks.new')" @click="show(null)" />
    <TaskSheet v-model:open="open" :task="editing" />
  </div>
</template>

<style scoped>
.t-board {
  display: grid;
  grid-template-columns: repeat(4, minmax(154px, 1fr));
  gap: 8px;
  overflow-x: auto;
  align-items: stretch;
}
.t-col {
  display: flex;
  min-width: 0;
  min-height: 360px;
  flex-direction: column;
  gap: 8px;
  padding: 6px;
  border-radius: 20px;
  background: var(--t-card);
}
</style>
