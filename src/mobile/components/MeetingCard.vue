<!-- One date of a meeting in a list. -->
<script setup lang="ts">
import { computed } from 'vue'
import type { MeetingOccurrence } from '@/bindings'
import { useFormat } from '@/composables/useFormat'
import { useAccountStore } from '@/stores/account'
import { meetingColor } from '../lib/meetingColor'

const props = defineProps<{ occurrence: MeetingOccurrence }>()
const format = useFormat()
const account = useAccountStore()
const color = computed(() => meetingColor(props.occurrence, account.status.user?.id ?? ''))
</script>

<template>
  <button type="button" class="t-meeting" :class="{ 'opacity-60': occurrence.myStatus === 'declined' }" :style="{ borderColor: color }">
    <span class="min-w-0 flex-1">
      <span class="block truncate text-sm font-medium">{{ occurrence.meeting.title }}</span>
      <span class="t-mut block truncate text-sm">{{ $t('timesheet.addKindMeeting') }}<template v-if="occurrence.meeting.location"> · {{ occurrence.meeting.location }}</template></span>
    </span>
    <span class="t-mut t-mono flex-none text-xs">{{ format.time(occurrence.startAt) }}–{{ format.time(occurrence.endAt) }}</span>
  </button>
</template>

<style scoped>
.t-meeting {
  display: flex;
  width: 100%;
  align-items: center;
  gap: 12px;
  min-height: 60px;
  padding: 8px 14px;
  border: 2px solid;
  border-radius: 16px;
  text-align: left;
}
</style>
