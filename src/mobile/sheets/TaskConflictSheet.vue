<!-- A timer is already on something else: pause it, mark its task done, only change the status, or nothing. -->
<script setup lang="ts">
import { computed } from 'vue'
import { pendingConflict } from '@/composables/useTaskConflict'
import BottomSheet from '../components/BottomSheet.vue'

const conflict = computed(() => pendingConflict.value?.conflict ?? null)
const what = computed(() => {
  const c = conflict.value
  return c ? (c.taskTitle ?? [c.activityName, c.projectName].filter(Boolean).join(' · ')) : ''
})
const open = computed({
  get: () => pendingConflict.value !== null,
  set: (v: boolean) => {
    if (!v) pendingConflict.value?.resolve(null)
  },
})
</script>

<template>
  <BottomSheet
    v-model:open="open"
    :title="conflict?.paused ? $t('tasks.conflict.titlePaused') : $t('tasks.conflict.titleRunning')"
    :description="$t('tasks.conflict.body', { what })"
    :width="440"
  >
    <div class="grid gap-3">
      <button type="button" class="t-btn !flex-col !gap-0 py-2" @click="pendingConflict?.resolve('switchPausePrevious')">
        <span>{{ $t('tasks.conflict.start') }}</span>
        <span class="text-[13px] font-normal">{{ $t('tasks.conflict.startHint') }}</span>
      </button>
      <button v-if="conflict?.taskId" type="button" class="t-btn t-btn-plain" @click="pendingConflict?.resolve('switchCompletePrevious')">
        {{ $t('tasks.conflict.complete') }}
      </button>
      <button type="button" class="t-btn t-btn-plain !flex-col !gap-0 py-2" @click="pendingConflict?.resolve('statusOnly')">
        <span>{{ $t('tasks.conflict.statusOnly') }}</span>
        <span class="t-mut text-[13px] font-normal">{{ $t('tasks.conflict.statusOnlyHint') }}</span>
      </button>
      <button type="button" class="t-btn t-btn-plain !border-0" @click="pendingConflict?.resolve(null)">{{ $t('common.cancel') }}</button>
    </div>
  </BottomSheet>
</template>
