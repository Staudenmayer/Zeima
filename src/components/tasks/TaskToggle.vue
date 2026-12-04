<script setup lang="ts">
import { Circle, CircleCheck } from '@lucide/vue'

// Done / to do, as a round check, so it is not mistaken for the row's selection checkbox.
defineProps<{ done: boolean }>()
const emit = defineEmits<{ toggle: [] }>()
</script>

<template>
  <button
    type="button"
    class="inline-flex shrink-0 cursor-pointer rounded-full focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
    :class="done ? 'text-primary' : 'text-muted-foreground hover:text-foreground'"
    :aria-label="done ? $t('tasks.markTodo') : $t('tasks.markDone')"
    @click.stop="emit('toggle')"
  >
    <CircleCheck v-if="done" class="size-4" />
    <Circle v-else class="size-4" />
  </button>
</template>
