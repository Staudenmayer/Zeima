<!-- Month calendar. `model` is a day (unix ms); `marked` are `YYYY-MM-DD` days with a dot. -->
<script setup lang="ts">
import { ChevronLeft, ChevronRight } from '@lucide/vue'
import { computed, ref, watch } from 'vue'
import { useFormat } from '@/composables/useFormat'
import { addMonths, startOfDay, toDateInput } from '@/lib/time'
import { monthGrid } from '../lib/time'
import BottomSheet from './BottomSheet.vue'

const open = defineModel<boolean>('open', { required: true })
const props = defineProps<{ modelValue: number; title: string; marked?: Set<string> }>()
const emit = defineEmits<{ 'update:modelValue': [day: number]; month: [month: number] }>()
const format = useFormat()

const month = ref(props.modelValue)
watch(open, (on) => on && (month.value = props.modelValue))
watch(month, (m) => emit('month', m), { immediate: true })
const cells = computed(() => monthGrid(month.value))
const selected = computed(() => toDateInput(props.modelValue))
const today = () => toDateInput(Date.now())

function pick(ms: number) {
  emit('update:modelValue', ms)
  open.value = false
}
</script>

<template>
  <BottomSheet v-model:open="open" :title="title" :width="440">
    <div class="mb-2 flex items-center gap-2">
      <button type="button" class="t-icon-btn" :aria-label="$t('timesheet.previous')" @click="month = addMonths(month, -1)"><ChevronLeft /></button>
      <div class="flex-1 text-center font-semibold" aria-live="polite">{{ format.monthYear(month) }}</div>
      <button type="button" class="t-icon-btn" :aria-label="$t('timesheet.next')" @click="month = addMonths(month, 1)"><ChevronRight /></button>
    </div>
    <div class="grid grid-cols-7 text-center">
      <div v-for="c in cells.slice(0, 7)" :key="c.date" class="t-mut text-xs">{{ format.weekday(c.ms) }}</div>
      <button
        v-for="c in cells"
        :key="c.date"
        type="button"
        class="t-day"
        :class="{ 't-day-out': !c.inMonth, 't-day-today': c.date === today() }"
        :aria-pressed="c.date === selected"
        :aria-label="format.longDate(c.ms)"
        @click="pick(c.ms)"
      >
        {{ Number(c.date.slice(8)) }}
        <span v-if="marked?.has(c.date)" class="t-day-mark" />
      </button>
    </div>
    <template #footer>
      <button type="button" class="t-btn t-btn-plain" @click="pick(startOfDay(Date.now()))">{{ $t('timesheet.today') }}</button>
      <button type="button" class="t-btn t-btn-plain" @click="open = false">{{ $t('common.cancel') }}</button>
    </template>
  </BottomSheet>
</template>

<style scoped>
.t-day {
  position: relative;
  height: 46px;
  margin: 1px auto;
  width: 100%;
  max-width: 48px;
  border-radius: 99px;
}
.t-day-out {
  color: var(--t-mut);
  opacity: 0.6;
}
.t-day-today {
  box-shadow: inset 0 0 0 2px var(--t-pri);
}
.t-day[aria-pressed='true'] {
  background: var(--t-pri);
  color: var(--t-onpri);
  font-weight: 600;
  opacity: 1;
}
.t-day-mark {
  position: absolute;
  bottom: 6px;
  left: 50%;
  width: 4px;
  height: 4px;
  margin-left: -2px;
  border-radius: 99px;
  background: currentColor;
}
</style>
