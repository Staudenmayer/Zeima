<!-- A task's due date; overdue is marked as on desktop. -->
<script setup lang="ts">
import { computed } from 'vue'
import type { TaskItem } from '@/bindings'
import { useFormat } from '@/composables/useFormat'
import { useToday } from '@/composables/useToday'
import { isOverdue } from '@/lib/tasks'
import { parseDate, toDateInput } from '@/lib/time'

const props = defineProps<{ task: TaskItem }>()
const format = useFormat()
const today = useToday()
const overdue = computed(() => isOverdue(props.task, toDateInput(today.value)))
</script>

<template>
  <span v-if="task.dueDate" class="whitespace-nowrap text-[13px]" :class="overdue ? 'font-semibold' : 't-mut'" :style="overdue ? { color: 'var(--t-danger)' } : {}">
    {{ format.shortDate(parseDate(task.dueDate)) }}<span v-if="overdue"> · {{ $t('tasks.overdue') }}</span>
  </span>
</template>
