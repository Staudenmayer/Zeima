<!-- A time (`HH:MM`, 24 h) moved in 15-minute steps, or typed (`14:30`, `2pm`, `930`). -->
<script setup lang="ts">
import { Minus, Plus } from '@lucide/vue'
import { ref, useId, watch } from 'vue'
import { formatTimeText, parseTimeText } from '@/lib/time'
import { useSettingsStore } from '@/stores/settings'
import { stepTime } from '../lib/time'

const model = defineModel<string>({ required: true })
defineProps<{ label: string; disabled?: boolean; error?: string }>()
const errorId = useId()
const settings = useSettingsStore()
const text = ref('')
const shown = () => (text.value = formatTimeText(model.value, settings.hour12))
watch([model, () => settings.hour12], shown, { immediate: true })

function typed() {
  const next = parseTimeText(text.value)
  if (next) model.value = next
  shown()
}
</script>

<template>
  <div>
    <div class="t-mut mb-1 text-sm">{{ label }}</div>
    <div class="t-step" :class="{ 't-step-invalid': error }">
      <button type="button" class="t-icon-btn" :disabled="disabled" :aria-label="$t('touch.earlier', { what: label })" @click="model = stepTime(model, -15)">
        <Minus :size="18" />
      </button>
      <!-- The hidden copy gives the field the width of its text, which a large system font makes wider. -->
      <span class="t-step-field">
        <span class="t-mono" aria-hidden="true">{{ text }}</span>
        <input
          v-model="text"
        class="t-mono"
        :aria-label="label"
        :aria-invalid="error ? true : undefined"
        :aria-describedby="error ? errorId : undefined"
        :disabled="disabled"
        autocomplete="off"
        enterkeyhint="done"
        @focus="($event.target as HTMLInputElement).select()"
        @change="typed"
        @keydown.enter.prevent="typed"
        />
      </span>
      <button type="button" class="t-icon-btn" :disabled="disabled" :aria-label="$t('touch.later', { what: label })" @click="model = stepTime(model, 15)">
        <Plus :size="18" />
      </button>
    </div>
    <p v-if="error" :id="errorId" class="t-error" role="alert">{{ error }}</p>
  </div>
</template>

<style scoped>
.t-step {
  display: flex;
  align-items: center;
  height: 56px;
  padding: 0 2px;
  border: 1px solid var(--t-bd);
  border-radius: 14px;
}
.t-step-invalid {
  border-color: var(--t-danger);
}
.t-step-field {
  display: grid;
  flex: 1;
  min-width: max-content;
}
.t-step-field > * {
  grid-area: 1 / 1;
  height: 44px;
  text-align: center;
  font-size: 16px;
  font-weight: 600;
}
.t-step-field > span {
  visibility: hidden;
  padding: 0 2px;
  white-space: pre;
}
.t-step input {
  width: 0;
  min-width: 100%;
  background: transparent;
}
</style>
