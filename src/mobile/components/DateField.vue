<!-- A date (`YYYY-MM-DD`) shown in the app's language and picked in `DatePickerSheet`. -->
<script setup lang="ts">
import { CalendarDays, X } from '@lucide/vue'
import { computed, ref, useId } from 'vue'
import { useFormat } from '@/composables/useFormat'
import { parseDate, toDateInput } from '@/lib/time'
import DatePickerSheet from './DatePickerSheet.vue'

const model = defineModel<string | null | undefined>({ required: true })
defineProps<{ label: string; clearable?: boolean; error?: string }>()
const format = useFormat()
const picking = ref(false)
const errorId = useId()
const shown = computed(() => (model.value ? format.day(parseDate(model.value)) : ''))
</script>

<template>
  <div class="min-w-0">
    <div class="t-mut mb-1 text-sm">{{ label }}</div>
    <div class="flex items-center gap-1">
      <button
        type="button"
        class="t-input flex min-w-0 flex-1 items-center gap-2 !px-3 text-left"
        :aria-label="`${label}: ${shown || $t('common.none')}`"
        :aria-invalid="error ? true : undefined"
        :aria-describedby="error ? errorId : undefined"
        @click="picking = true"
      >
        <CalendarDays :size="18" class="t-mut flex-none" />
        <span class="min-w-0" :class="{ 't-mut': !shown }">{{ shown || $t('common.none') }}</span>
      </button>
      <button v-if="clearable && model" type="button" class="t-icon-btn" :aria-label="$t('touch.form.clear', { field: label })" @click="model = null">
        <X :size="20" />
      </button>
    </div>
    <p v-if="error" :id="errorId" class="t-error" role="alert">{{ error }}</p>
    <DatePickerSheet v-model:open="picking" :title="label" :model-value="model ? parseDate(model) : Date.now()" @update:model-value="model = toDateInput($event)" />
  </div>
</template>
