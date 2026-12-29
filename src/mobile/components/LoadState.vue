<!-- Loading and error around a page's content; the slot shows once the data is there. -->
<script setup lang="ts">
defineProps<{ loading: boolean; error: string }>()
const emit = defineEmits<{ retry: [] }>()
</script>

<template>
  <div v-if="error" class="rounded-2xl border p-5 text-center" style="border-color: var(--t-bd)" role="alert">
    <p style="color: var(--t-danger)">{{ error }}</p>
    <button type="button" class="t-btn t-btn-plain mt-3 !min-h-12" @click="emit('retry')">{{ $t('account.retry') }}</button>
  </div>
  <div v-else-if="loading" class="grid gap-3" role="status" :aria-label="$t('touch.tasks.loading')">
    <div v-for="n in 3" :key="n" class="h-16 animate-pulse rounded-2xl" style="background: var(--t-card)" />
  </div>
  <slot v-else />
</template>
