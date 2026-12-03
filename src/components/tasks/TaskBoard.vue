<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue'
import { ChevronLeft, ChevronRight, Plus } from '@lucide/vue'
import type { TaskItem, TaskStatus } from '@/bindings'
import { Button } from '@/components/ui/button'
import { useLiveTracked } from '@/composables/useLiveTracked'
import { STATUSES, dropTask, overEstimate, progressPct, sortForBoard, statusColor } from '@/lib/tasks'
import { useTasksStore } from '@/stores/tasks'
import TaskDue from './TaskDue.vue'
import TaskStart from './TaskStart.vue'
import TaskTitle from './TaskTitle.vue'
import TaskTracked from './TaskTracked.vue'

const props = defineProps<{ items: TaskItem[] }>()
const emit = defineEmits<{ open: [task: TaskItem]; add: [status: TaskStatus]; error: [err: unknown] }>()

const tasks = useTasksStore()
const live = useLiveTracked()
/** Statuses shown before the backend has confirmed them (a card dropped on another column). */
const pending = reactive(new Map<string, TaskStatus>())
const shown = computed(() => props.items.map((t) => (pending.has(t.id) ? { ...t, status: pending.get(t.id)! } : t)))
// Once the stored status is what was dropped, the pending one is no longer needed.
watch(
  () => props.items,
  (items) => {
    for (const t of items) if (pending.get(t.id) === t.status) pending.delete(t.id)
  },
)
const columns = computed(() =>
  STATUSES.map((s, index) => ({
    ...s,
    index,
    items: sortForBoard(shown.value.filter((t) => t.status === s.value)),
  })),
)

const dragging = ref<string | null>(null)
const over = ref<TaskStatus | null>(null)
function onDragStart(e: DragEvent, task: TaskItem) {
  dragging.value = task.id
  if (e.dataTransfer) {
    e.dataTransfer.effectAllowed = 'move'
    e.dataTransfer.setData('text/plain', task.id)
  }
}
function onDragEnd() {
  dragging.value = null
  over.value = null
}
function onDrop(status: TaskStatus) {
  const task = shown.value.find((t) => t.id === dragging.value)
  onDragEnd()
  if (task) void dropTask(task, status, pending, tasks.setStatusAsking, (err) => emit('error', err))
}

async function run(action: () => Promise<unknown>) {
  try {
    await action()
  } catch (err) {
    emit('error', err)
  }
}
const move = (task: TaskItem, by: -1 | 1) => run(() => tasks.setStatusAsking(task.id, STATUSES[STATUSES.findIndex((s) => s.value === task.status) + by]!.value))
</script>

<template>
  <div class="grid h-full min-h-0 gap-4 overflow-x-auto" style="grid-template-columns: repeat(4, minmax(240px, 1fr))">
    <section
      v-for="col in columns"
      :key="col.value"
      class="flex min-h-0 flex-col gap-3 overflow-y-auto rounded-[10px] border-2 border-transparent bg-muted/50 p-3 transition-colors"
      :class="over === col.value && dragging ? 'border-primary/60 bg-primary/5' : ''"
      @dragover.prevent="over = col.value"
      @dragleave="over === col.value && (over = null)"
      @drop.prevent="onDrop(col.value)"
    >
      <header class="flex items-center gap-2">
        <span class="size-2 shrink-0 rounded-full" :style="{ backgroundColor: statusColor(col.value) }" />
        <span class="font-semibold">{{ $t(`tasks.statuses.${col.value}`) }}</span>
        <span class="text-sm text-muted-foreground">{{ col.items.length }}</span>
        <Button
          size="icon"
          variant="ghost"
          class="ml-auto size-7"
          :title="$t('tasks.add')"
          :aria-label="$t('tasks.add')"
          @click="emit('add', col.value)"
        ><Plus /></Button>
      </header>
      <p v-if="col.items.length === 0" class="py-4 text-center text-sm text-muted-foreground">{{ $t('tasks.nothingHere') }}</p>
      <article
        v-for="task in col.items"
        :key="task.id"
        class="grid gap-3 rounded-[10px] border bg-background p-3"
        :class="dragging === task.id ? 'opacity-50' : ''"
        draggable="true"
        @dragstart="onDragStart($event, task)"
        @dragend="onDragEnd"
      >
        <div class="flex items-start gap-2">
          <TaskTitle class="flex-1" :task="task" @open="emit('open', task)" />
          <TaskStart class="flex-none" :task="task" />
        </div>
        <p v-if="task.note.trim()" class="line-clamp-2 whitespace-pre-line text-xs text-muted-foreground">{{ task.note }}</p>
        <TaskDue :task="task" />
        <div class="grid grid-cols-[1.75rem_minmax(0,1fr)_1.75rem] items-center gap-x-1">
          <Button
            size="icon"
            variant="ghost"
            class="size-7"
            :class="col.index > 0 ? '' : 'invisible'"
            :disabled="col.index === 0"
            :tabindex="col.index > 0 ? 0 : -1"
            :title="$t('tasks.moveBack')"
            :aria-label="$t('tasks.moveBack')"
            :aria-hidden="col.index === 0 || undefined"
            @click.stop="move(task, -1)"
          ><ChevronLeft /></Button>
          <div class="h-1 w-full overflow-hidden rounded-full" :class="progressPct(live(task), task.estimateMinutes) !== null ? 'bg-muted' : 'invisible'">
            <div
              v-if="progressPct(live(task), task.estimateMinutes) !== null"
              class="h-full rounded-full"
              :class="overEstimate(live(task), task.estimateMinutes) ? 'bg-[#dc2626]' : 'bg-primary'"
              :style="{ width: `${progressPct(live(task), task.estimateMinutes)}%` }"
            />
          </div>
          <Button
            size="icon"
            variant="ghost"
            class="size-7"
            :class="col.index < STATUSES.length - 1 ? '' : 'invisible'"
            :disabled="col.index === STATUSES.length - 1"
            :tabindex="col.index < STATUSES.length - 1 ? 0 : -1"
            :title="$t('tasks.moveForward')"
            :aria-label="$t('tasks.moveForward')"
            :aria-hidden="col.index === STATUSES.length - 1 || undefined"
            @click.stop="move(task, 1)"
          ><ChevronRight /></Button>
          <TaskTracked text-only class="col-start-2 text-center text-xs" :task="task" />
        </div>
      </article>
    </section>
  </div>
</template>
