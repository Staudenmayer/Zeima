<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { commands, events, type AddonMeetingResponse, type MeetingOccurrence } from '@/bindings'
import { call } from '@/lib/ipc'
import { externalAnswers } from '@/lib/meetingPeople'
import { useOrgStore } from '@/stores/org'

// What the participants answered in another calendar (an addon such as Microsoft
// 365 reports it). Shown beside Zeima's own answers; it does not change them.
const props = defineProps<{ occurrence: MeetingOccurrence }>()
const org = useOrgStore()
const responses = ref<AddonMeetingResponse[]>([])
const key = computed(() => `${props.occurrence.meeting.id}@${props.occurrence.startAt}`)
async function load() {
  const asked = key.value
  try {
    const found = await call(commands.addonMeetingResponses(props.occurrence.meeting.id, props.occurrence.startAt))
    if (asked === key.value) responses.value = found
  } catch {
    responses.value = []
  }
}
watch(key, () => { responses.value = []; void load() }, { immediate: true })
// An addon synced: it may know newer answers.
const unlisten = events.dataChanged.listen((e) => { if (e.payload.kinds.includes('timeline')) void load() })
onBeforeUnmount(() => void unlisten.then((stop) => stop()))
const sources = computed(() => externalAnswers(responses.value))
</script>

<template>
  <div v-for="source in sources" :key="source.addonId" class="grid gap-1.5">
    <h3 class="text-xs font-medium text-muted-foreground">{{ $t('meetings.answersFrom', { source: source.addonName }) }}</h3>
    <ul class="grid gap-1">
      <li v-for="(a, i) in source.answers" :key="a.userId ?? a.email ?? i" class="flex items-center gap-2">
        <span class="min-w-0 flex-1 truncate" :title="a.email ?? undefined">{{ (a.userId && org.nameOf(a.userId)) || a.name || a.email || $t('team.someone') }}</span>
        <span class="flex items-center gap-1.5 text-xs" :style="{ color: a.color }">
          <span class="size-2 rounded-full" :style="{ backgroundColor: a.color }" />{{ $t(`meetings.answers.${a.answer}`) }}
        </span>
      </li>
    </ul>
  </div>
</template>
