<script setup lang="ts">
import { computed } from 'vue'
import { Button } from '@/components/ui/button'
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { pendingConflict } from '@/composables/useTaskConflict'

// A timer is already on something else: pause it, mark its task done, or leave everything as it is.
const conflict = computed(() => pendingConflict.value?.conflict ?? null)
const what = computed(() => {
  const c = conflict.value
  if (!c) return ''
  if (c.taskTitle) return c.taskTitle
  return [c.activityName, c.projectName].filter(Boolean).join(' · ')
})
const open = computed({
  get: () => pendingConflict.value !== null,
  set: (v: boolean) => {
    if (!v) pendingConflict.value?.resolve(null)
  },
})
</script>

<template>
  <Dialog v-model:open="open">
    <DialogContent class="sm:max-w-md">
      <DialogHeader>
        <DialogTitle>{{ conflict?.paused ? $t('tasks.conflict.titlePaused') : $t('tasks.conflict.titleRunning') }}</DialogTitle>
        <DialogDescription>{{ $t('tasks.conflict.body', { what }) }}</DialogDescription>
      </DialogHeader>
      <DialogFooter class="sm:flex-col sm:space-x-0">
        <Button @click="pendingConflict?.resolve('switchPausePrevious')">{{ $t('tasks.conflict.pause') }}</Button>
        <Button v-if="conflict?.taskId" variant="outline" @click="pendingConflict?.resolve('switchCompletePrevious')">{{ $t('tasks.conflict.complete') }}</Button>
        <Button variant="ghost" @click="pendingConflict?.resolve(null)">{{ $t('common.cancel') }}</Button>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
