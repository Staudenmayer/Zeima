<script setup lang="ts">
withDefaults(defineProps<{ size?: number }>(), { size: 30 })
</script>

<template>
  <svg :width="size" :height="size" viewBox="0 0 64 64" fill="none" aria-hidden="true" style="flex:none;display:block">
    <circle cx="32" cy="36" r="24" stroke="var(--blue)" stroke-width="5" />
    <path d="M32 5v7M26 5h12" stroke="var(--blue)" stroke-width="5" stroke-linecap="round" />
    <path d="M23 29h18L23 44h18" stroke="var(--fg)" stroke-width="5" stroke-linecap="round" stroke-linejoin="round" />
  </svg>
</template>
