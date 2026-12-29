<script setup lang="ts">
defineProps<{ text: string }>()
</script>

<template>
  <div class="t-mut rounded-2xl border border-dashed p-5 text-center" style="border-color: var(--t-bd)">
    <p>{{ text }}</p>
    <slot />
  </div>
</template>
