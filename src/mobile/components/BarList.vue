<!-- Labelled share bars (projects, budgets, cost centers). -->
<script setup lang="ts">
defineProps<{ rows: { key: string; label: string; value: string; pct: number; color?: string; dot?: string }[] }>()
</script>

<template>
  <ul class="grid gap-3">
    <li v-for="r in rows" :key="r.key">
      <div class="mb-1 flex items-center gap-2 text-sm">
        <span v-if="r.dot" class="t-dot" :style="{ background: r.dot }" />
        <span class="min-w-0 flex-1 truncate">{{ r.label }}</span>
        <span class="t-mono flex-none">{{ r.value }}</span>
      </div>
      <div class="t-track"><span :style="{ width: `${Math.min(100, r.pct)}%`, background: r.color }" /></div>
    </li>
  </ul>
</template>
