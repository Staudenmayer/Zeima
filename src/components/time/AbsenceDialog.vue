<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { toast } from 'vue-sonner'
import { commands, type Absence, type HalfDay } from '@/bindings'
import { Button } from '@/components/ui/button'
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import DateInput from '@/components/time/DateInput.vue'
import { Label } from '@/components/ui/label'
import TimeInput from '@/components/time/TimeInput.vue'
import { Switch } from '@/components/ui/switch'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Textarea } from '@/components/ui/textarea'
import { absenceTimes } from '@/lib/absenceItems'
import { call, errorMessage } from '@/lib/ipc'
import { toDateInput } from '@/lib/time'
import { useWorkStore } from '@/stores/work'

const props = defineProps<{ absence: Absence | null }>()
const open = defineModel<boolean>('open', { required: true })

const work = useWorkStore()
const typeId = ref('')
const startDate = ref('')
const endDate = ref('')
const half = ref<'none' | HalfDay>('none')
const fullDay = ref(true)
const startTime = ref('')
const endTime = ref('')
const note = ref('')
const saving = ref(false)

const DEFAULT_TIMES = { start: '09:00', end: '10:00' }
const singleDay = computed(() => startDate.value === endDate.value)
const timeError = computed(() => {
  if (fullDay.value || !startTime.value || !endTime.value) return null
  if (singleDay.value) return endTime.value <= startTime.value ? 'endAfterStart' : null
  return endTime.value === '00:00' ? 'endMidnight' : null
})
const timesValid = computed(() => fullDay.value || (!!startTime.value && !!endTime.value && !timeError.value))

/** Each side starts afresh: no half day with times, no times with a whole day. */
function setFullDay(on: boolean) {
  fullDay.value = on
  half.value = 'none'
  startTime.value = DEFAULT_TIMES.start
  endTime.value = DEFAULT_TIMES.end
}

watch(open, (isOpen) => {
  if (!isOpen) return
  const a = props.absence
  const today = toDateInput(Date.now())
  typeId.value = a?.typeId ?? work.absenceTypes[0]?.id ?? ''
  startDate.value = a?.startDate ?? today
  endDate.value = a?.endDate ?? today
  half.value = a?.halfDay ?? 'none'
  const times = a ? absenceTimes(a) : null
  fullDay.value = !times
  startTime.value = times?.start ?? DEFAULT_TIMES.start
  endTime.value = times?.end ?? DEFAULT_TIMES.end
  note.value = a?.note ?? ''
})

watch(startDate, (start) => {
  if (endDate.value < start) endDate.value = start
})
watch(singleDay, (single) => {
  if (!single) half.value = 'none'
})

async function save() {
  if (!timesValid.value) return
  saving.value = true
  try {
    await call(
      commands.absenceSave(props.absence?.id ?? null, {
        typeId: typeId.value,
        startDate: startDate.value,
        endDate: endDate.value,
        halfDay: fullDay.value && half.value !== 'none' ? half.value : null,
        startTime: fullDay.value ? null : startTime.value,
        endTime: fullDay.value ? null : endTime.value,
        note: note.value,
      }),
    )
    open.value = false
  } catch (err) {
    toast.error(errorMessage(err))
  } finally {
    saving.value = false
  }
}
</script>

<template>
  <Dialog v-model:open="open">
    <DialogContent :aria-describedby="undefined" class="sm:max-w-md">
      <DialogHeader>
        <DialogTitle>{{ absence ? $t('absences.edit') : $t('absences.add') }}</DialogTitle>
      </DialogHeader>
      <form class="grid gap-4" @submit.prevent="save">
        <div class="grid gap-2">
          <Label>{{ $t('absences.type') }}</Label>
          <Select v-model="typeId">
            <SelectTrigger class="w-full"><SelectValue /></SelectTrigger>
            <SelectContent>
              <SelectItem v-for="t in work.absenceTypes" :key="t.id" :value="t.id">
                <span class="inline-flex items-center gap-2">
                  <span class="size-2.5 rounded-full" :style="{ backgroundColor: t.color }" />
                  {{ work.absenceTypeName(t) }}
                </span>
              </SelectItem>
            </SelectContent>
          </Select>
        </div>
        <label class="flex items-center justify-between gap-4 text-sm">
          {{ $t('absences.fullDay') }}
          <Switch :model-value="fullDay" @update:model-value="setFullDay" />
        </label>
        <div class="grid grid-cols-2 gap-3 phone:grid-cols-1">
          <div class="grid gap-2">
            <Label for="absence-from">{{ $t('absences.from') }}</Label>
            <DateInput id="absence-from" v-model="startDate" required />
            <template v-if="!fullDay">
              <Label for="absence-start-time">{{ $t('absences.startTime') }}</Label>
              <TimeInput id="absence-start-time" v-model="startTime" />
            </template>
          </div>
          <div class="grid gap-2">
            <Label for="absence-to">{{ $t('absences.to') }}</Label>
            <DateInput id="absence-to" v-model="endDate" :min="startDate" required />
            <template v-if="!fullDay">
              <Label for="absence-end-time">{{ $t('absences.endTime') }}</Label>
              <TimeInput id="absence-end-time" v-model="endTime" />
            </template>
          </div>
        </div>
        <p v-if="timeError" role="alert" class="text-sm text-destructive">{{ $t(`absences.errors.${timeError}`) }}</p>
        <div v-if="fullDay && singleDay" class="grid gap-2">
          <Label>{{ $t('absences.halfDay') }}</Label>
          <Select v-model="half">
            <SelectTrigger class="w-full"><SelectValue /></SelectTrigger>
            <SelectContent>
              <SelectItem v-for="h in ['none', 'am', 'pm']" :key="h" :value="h">{{ $t(`absences.halfDays.${h}`) }}</SelectItem>
            </SelectContent>
          </Select>
        </div>
        <div class="grid gap-2">
          <Label for="absence-note">{{ $t('entry.note') }}</Label>
          <Textarea id="absence-note" v-model="note" rows="2" />
        </div>
        <DialogFooter>
          <Button type="button" variant="outline" @click="open = false">{{ $t('common.cancel') }}</Button>
          <Button type="submit" :disabled="saving || !typeId || !timesValid">{{ $t('common.save') }}</Button>
        </DialogFooter>
      </form>
    </DialogContent>
  </Dialog>
</template>
