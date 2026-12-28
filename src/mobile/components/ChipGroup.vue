<!-- A row of choices, one selected. With `clearable`, tapping the selected one again selects none. -->
<script setup lang="ts" generic="T extends string">
import { Plus } from '@lucide/vue'

export interface Chip<V> {
  value: V
  label: string
  color?: string
  count?: number
}
const model = defineModel<T | null>({ required: true })
const props = defineProps<{ options: Chip<T>[]; label: string; clearable?: boolean; scroll?: boolean; addLabel?: string }>()
defineEmits<{ add: [] }>()
const pick = (v: T) => (model.value = props.clearable && model.value === v ? null : v)
</script>

<template>
  <div class="flex gap-2" :class="scroll ? 't-chips-scroll' : 'flex-wrap'" role="group" :aria-label="label">
    <button
      v-for="o in options"
      :key="o.value"
      type="button"
      class="t-chip"
      :aria-pressed="model === o.value"
      @click="pick(o.value)"
    >
      <span v-if="o.color" class="t-dot" :style="{ background: o.color }" />
      <span class="truncate">{{ o.label }}</span>
      <span v-if="o.count !== undefined" class="opacity-70">{{ o.count }}</span>
    </button>
    <button v-if="addLabel" type="button" class="t-chip t-chip-add" @click="$emit('add')">
      <Plus :size="16" />{{ addLabel }}
    </button>
  </div>
</template>

<style scoped>
.t-chip {
  display: inline-flex;
  flex: none;
  align-items: center;
  gap: 8px;
  max-width: 100%;
  min-height: 44px;
  padding: 0 16px;
  border: 1px solid var(--t-bd);
  border-radius: 999px;
  font-size: 14px;
}
.t-chip[aria-pressed='true'] {
  border-color: var(--t-pri);
  background: var(--t-pri);
  color: var(--t-onpri);
  font-weight: 600;
}
.t-chip[aria-pressed='true'] .t-dot {
  box-shadow: 0 0 0 2px var(--t-onpri);
}
.t-chip-add {
  border-style: dashed;
}
.t-chips-scroll {
  overflow-x: auto;
  scrollbar-width: none;
}
</style>
