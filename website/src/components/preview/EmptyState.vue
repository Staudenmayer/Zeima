<script setup lang="ts">
// Dashed placeholder of a dashboard card without data.
defineProps<{ icon: 'clock' | 'target' | 'bank'; text: string }>()

const PATHS = {
  clock: 'M2 12a10 10 0 1 0 20 0a10 10 0 1 0-20 0M12 6v6l4 2',
  target: 'M2 12a10 10 0 1 0 20 0a10 10 0 1 0-20 0M6 12a6 6 0 1 0 12 0a6 6 0 1 0-12 0M10 12a2 2 0 1 0 4 0a2 2 0 1 0-4 0',
  bank: 'M3 22h18M6 18v-7M10 18v-7M14 18v-7M18 18v-7M12 2 3 7h18z',
}
</script>

<template>
  <div class="empty">
    <svg width="32" height="32" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path :d="PATHS[icon]" /></svg>
    <p>{{ text }}</p>
  </div>
</template>

<style scoped>
.empty { display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 12px; padding: clamp(20px, 6cqw, 40px) 12px; border: 1px dashed var(--border); border-radius: 10px; text-align: center; color: var(--muted-foreground); }
.empty p { margin: 0; }
</style>
