<!-- Back, the shown period (opens the date picker), forward, and "This week" when elsewhere. -->
<script setup lang="ts">
import { CalendarDays, ChevronLeft, ChevronRight } from '@lucide/vue'

defineProps<{ title: string; sub?: string; pill?: string | null; prevLabel: string; nextLabel: string }>()
defineEmits<{ prev: []; next: []; pick: []; now: [] }>()
</script>

<template>
  <div>
    <div class="flex items-center gap-1">
      <button type="button" class="t-icon-btn t-nav-arrow" :aria-label="prevLabel" @click="$emit('prev')"><ChevronLeft :size="22" /></button>
      <button
        type="button"
        class="flex min-h-12 min-w-0 flex-1 flex-col items-center justify-center rounded-2xl leading-5"
        aria-haspopup="dialog"
        :aria-label="`${$t('common.pickDate')}: ${title}`"
        @click="$emit('pick')"
      >
        <span class="flex max-w-full items-center gap-1.5 font-semibold">
          <span class="truncate">{{ title }}</span><CalendarDays :size="16" class="flex-none" />
        </span>
        <span v-if="sub" class="t-mut max-w-full truncate text-[13px]">{{ sub }}</span>
      </button>
      <button type="button" class="t-icon-btn t-nav-arrow" :aria-label="nextLabel" @click="$emit('next')"><ChevronRight :size="22" /></button>
    </div>
    <div v-if="pill" class="mt-1 text-center">
      <button type="button" class="min-h-11 rounded-full border px-5 text-sm font-semibold" style="border-color: var(--t-bd); color: var(--t-pri)" @click="$emit('now')">{{ pill }}</button>
    </div>
  </div>
</template>

<style scoped>
.t-nav-arrow {
  border: 1px solid var(--t-bd);
}
</style>
