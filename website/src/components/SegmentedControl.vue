<script setup lang="ts" generic="T extends string">
// Pressed-button group (OS picker, install method). Real buttons with aria-pressed.
interface Props {
  options: { id: T; label: string }[]
  modelValue: T
  label: string
  variant?: 'light' | 'theme' // 'light' = white card (download), 'theme' = follows the site theme
}
withDefaults(defineProps<Props>(), { variant: 'light' })
defineEmits<{ 'update:modelValue': [value: T] }>()
</script>

<template>
  <div role="group" :aria-label="label" class="seg" :class="`seg--${variant}`">
    <button
      v-for="o in options"
      :key="o.id"
      type="button"
      class="seg__btn"
      :class="{ 'seg__btn--on': o.id === modelValue }"
      :aria-pressed="o.id === modelValue"
      @click="$emit('update:modelValue', o.id)"
    >{{ o.label }}</button>
  </div>
</template>

<style scoped>
.seg { display: flex; gap: 4px; padding: 4px; }
.seg--light { background: #eef2f7; border-radius: 14px; }
.seg--theme { flex-wrap: wrap; background: var(--bg2); border: 1px solid var(--bd); border-radius: 14px; align-self: flex-start; }
.seg__btn { border: 0; font: inherit; font-size: 15px; font-weight: 500; cursor: pointer; background: transparent; }
.seg--light .seg__btn { flex: 1; height: 44px; border-radius: 11px; color: #475569; }
.seg--light .seg__btn--on { background: #fff; color: #0f172a; box-shadow: 0 1px 3px rgba(15,23,42,.18); }
.seg--theme .seg__btn { height: 44px; padding: 0 20px; border-radius: 11px; color: var(--fg); }
.seg--theme .seg__btn--on { background: var(--card); box-shadow: 0 1px 3px rgba(15,23,42,.18); }
</style>
