<script setup lang="ts" generic="T extends string">
const model = defineModel<T>({ required: true })
defineProps<{ options: { value: T; label: string }[]; label: string }>()
</script>

<template>
  <div class="t-seg" role="group" :aria-label="label">
    <button v-for="o in options" :key="o.value" type="button" :aria-pressed="model === o.value" @click="model = o.value">
      {{ o.label }}
    </button>
  </div>
</template>

<style scoped>
.t-seg {
  display: flex;
  gap: 4px;
  padding: 4px;
  border-radius: 16px;
  background: var(--t-card);
}
.t-seg button {
  flex: 1;
  min-width: 0;
  min-height: 44px;
  padding: 0 8px;
  border-radius: 12px;
  font-size: 14px;
  font-weight: 500;
}
.t-seg button[aria-pressed='true'] {
  background: var(--t-raised);
  box-shadow: 0 1px 4px rgb(15 23 42 / 0.2);
  font-weight: 600;
}
</style>
