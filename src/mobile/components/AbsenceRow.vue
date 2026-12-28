<!-- One line of an absence (or a public holiday): colour, what, mark and when. -->
<script setup lang="ts">
defineProps<{ color: string; title: string; when: string; badge?: string; danger?: boolean; clickable?: boolean }>()
</script>

<template>
  <component :is="clickable ? 'button' : 'div'" :type="clickable ? 'button' : undefined" class="t-abs">
    <span class="h-9 w-1.5 flex-none rounded-full" :style="{ background: color }" />
    <span class="min-w-0 flex-1">
      <span class="block font-medium break-words">{{ title }}</span>
      <span v-if="badge" class="block text-xs font-medium" :class="{ 't-mut': !danger }" :style="danger ? { color: 'var(--t-danger)' } : {}">{{ badge }}</span>
    </span>
    <span class="t-mut flex-none text-right text-sm">{{ when }}</span>
  </component>
</template>

<style scoped>
.t-abs {
  display: flex;
  width: 100%;
  min-height: 52px;
  align-items: center;
  gap: 12px;
  text-align: left;
}
@media (min-width: 600px) {
  .t-abs {
    min-height: 56px;
    padding: 0 14px;
    border: 1px solid var(--t-bd);
    border-radius: 16px;
  }
}
</style>
