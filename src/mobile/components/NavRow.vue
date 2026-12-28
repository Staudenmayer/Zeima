<!-- A row of a grouped list that opens a sub-page. -->
<script setup lang="ts">
import { ChevronRight, type LucideIcon } from '@lucide/vue'

defineProps<{ label: string; sub?: string; icon?: LucideIcon }>()
</script>

<template>
  <button type="button" class="flex min-h-14 w-full items-center gap-3 py-2 text-left">
    <component :is="icon" v-if="icon" :size="22" class="t-mut flex-none" />
    <span class="min-w-0 flex-1">
      <span class="block font-medium break-words">{{ label }}</span>
      <span v-if="sub" class="t-mut block truncate text-[13px] leading-5">{{ sub }}</span>
    </span>
    <ChevronRight :size="20" class="t-mut flex-none" />
  </button>
</template>
