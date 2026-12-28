<script setup lang="ts">
import BottomSheet from './BottomSheet.vue'

const open = defineModel<boolean>('open', { required: true })
defineProps<{ title: string; description?: string; confirmLabel: string; danger?: boolean }>()
const emit = defineEmits<{ confirm: [] }>()
function confirm() {
  open.value = false
  emit('confirm')
}
</script>

<template>
  <BottomSheet v-model:open="open" :title="title" :description="description" :width="440">
    <slot />
    <template #footer>
      <button type="button" class="t-btn t-btn-plain" @click="open = false">{{ $t('common.cancel') }}</button>
      <button type="button" class="t-btn" :class="{ 't-btn-danger': danger }" @click="confirm">{{ confirmLabel }}</button>
    </template>
  </BottomSheet>
</template>
