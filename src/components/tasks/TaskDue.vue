<script setup lang="ts">
import { computed } from 'vue'
import type { TaskItem } from '@/bindings'
import { useFormat } from '@/composables/useFormat'
import { isOverdue } from '@/lib/tasks'
import { parseDate, toDateInput } from '@/lib/time'

const props = defineProps<{ task: TaskItem }>()
const format = useFormat()

const text = computed(() => (props.task.dueDate ? format.shortDate(parseDate(props.task.dueDate)) : ''))
const overdue = computed(() => isOverdue(props.task, toDateInput(Date.now())))
</script>

<template>
  <span
    class="text-sm"
    :class="overdue ? 'font-semibold text-[#dc2626]' : task.dueDate ? '' : 'text-muted-foreground'"
    :title="overdue ? $t('tasks.overdue') : undefined"
  >{{ task.dueDate ? text : $t('tasks.noDate') }}</span>
</template>
