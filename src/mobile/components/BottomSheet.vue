<!-- A sheet from the bottom on phone (drag the handle or title down to dismiss), a centred dialog on tablet.
     Focus is trapped, Escape, the scrim and Android's back close it. The footer stays above the keyboard. -->
<script setup lang="ts">
import { X } from '@lucide/vue'
import { onBeforeUnmount, ref, watch } from 'vue'
import { DialogContent, DialogDescription, DialogOverlay, DialogPortal, DialogRoot, DialogTitle } from 'reka-ui'
import { backStack } from '../composables/backStack'
import { useIsTablet } from '../composables/useLayout'
import { openSheets } from '../composables/openSheets'

const open = defineModel<boolean>('open', { required: true })
withDefaults(defineProps<{ title: string; description?: string; width?: number; error?: string }>(), { description: '', width: 520, error: '' })
const tablet = useIsTablet()
const drag = ref(0)

let release: (() => void) | undefined
watch(
  open,
  (value) => {
    release?.()
    release = undefined
    if (value) {
      const back = backStack().push(() => (open.value = false))
      openSheets.value++
      release = () => {
        openSheets.value--
        back()
      }
    }
    drag.value = 0
  },
  { immediate: true },
)
onBeforeUnmount(() => release?.())

let from: { y: number; t: number } | null = null
function down(e: PointerEvent) {
  if (tablet.value || (e.target as HTMLElement).closest('button')) return
  from = { y: e.clientY, t: e.timeStamp }
  ;(e.currentTarget as HTMLElement).setPointerCapture(e.pointerId)
}
function move(e: PointerEvent) {
  if (from) drag.value = Math.max(0, e.clientY - from.y)
}
function up(e: PointerEvent) {
  if (!from) return
  const fast = drag.value > 30 && drag.value / Math.max(1, e.timeStamp - from.t) > 0.5
  from = null
  if (drag.value > 120 || fast) open.value = false
  else drag.value = 0
}
</script>

<template>
  <DialogRoot v-model:open="open">
    <DialogPortal>
      <DialogOverlay class="t-scrim" />
      <DialogContent
        class="touch-ui t-sheet"
        :class="{ 't-sheet-dialog': tablet }"
        :style="{ '--t-sheet-w': `${width}px`, transform: drag ? `translateY(${drag}px)` : undefined }"
        v-bind="description ? {} : { 'aria-describedby': undefined }"
        @open-auto-focus="(e: Event) => { e.preventDefault(); (e.target as HTMLElement).focus({ preventScroll: true }) }"
      >
        <div class="t-sheet-head" @pointerdown="down" @pointermove="move" @pointerup="up" @pointercancel="up">
          <span v-if="!tablet" class="t-grab" aria-hidden="true" />
          <div class="flex items-start gap-3">
            <div class="min-w-0 flex-1 pt-2">
              <DialogTitle class="text-xl leading-7 font-semibold">{{ title }}</DialogTitle>
              <DialogDescription v-if="description" class="t-mut text-sm">{{ description }}</DialogDescription>
            </div>
            <button type="button" class="t-icon-btn" :aria-label="$t('common.close')" @click="open = false"><X :size="22" /></button>
          </div>
        </div>
        <div class="t-sheet-body"><slot /></div>
        <!-- Outside the scrolling body: an error must be seen wherever the person scrolled. -->
        <p v-if="error" class="t-sheet-error" role="alert">{{ error }}</p>
        <div v-if="$slots.footer" class="t-sheet-foot"><slot name="footer" /></div>
      </DialogContent>
    </DialogPortal>
  </DialogRoot>
</template>

<style>
.t-scrim {
  position: fixed;
  inset: 0;
  z-index: 50;
  background: rgb(2 6 23 / 0.55);
}
.t-sheet {
  position: fixed;
  z-index: 50;
  left: 0;
  right: 0;
  bottom: var(--t-kb, 0px);
  display: flex;
  flex-direction: column;
  max-height: calc(100dvh - var(--t-kb, 0px) - var(--safe-t) - 16px);
  padding: 0 var(--safe-r) 0 var(--safe-l);
  border-radius: 28px 28px 0 0;
  background: var(--t-bg);
  outline: none;
}
.t-sheet[data-state='open'] {
  animation: t-up 0.2s ease-out;
}
.t-sheet-dialog {
  left: 50%;
  right: auto;
  bottom: auto;
  top: calc((100dvh - var(--t-kb, 0px) + var(--safe-t) - var(--safe-b)) / 2);
  max-height: calc(100dvh - var(--t-kb, 0px) - var(--safe-t) - var(--safe-b) - 16px);
  translate: -50% -50%;
  width: min(var(--t-sheet-w), calc(100vw - 32px));
  border: 1px solid var(--t-bd);
  border-radius: 28px;
  box-shadow: 0 24px 64px rgb(2 6 23 / 0.4);
}
.t-sheet-dialog[data-state='open'] {
  animation: t-in 0.15s ease-out;
}
.t-sheet-head {
  padding: 8px 20px 4px;
  touch-action: none;
}
.t-sheet-dialog .t-sheet-head {
  padding-top: 16px;
}
.t-grab {
  display: block;
  width: 44px;
  height: 5px;
  margin: 0 auto 4px;
  border-radius: 99px;
  background: var(--t-bd);
}
.t-sheet-body {
  min-height: 0;
  overflow-y: auto;
  overscroll-behavior: contain;
  padding: 8px 20px 16px;
}
.t-sheet-error {
  flex: none;
  max-height: 30dvh;
  overflow-y: auto;
  padding: 8px 20px 0;
  color: var(--t-danger);
  font-size: 14px;
  overflow-wrap: anywhere;
}
.t-sheet-foot {
  display: flex;
  gap: 12px;
  padding: 8px 20px calc(16px + var(--safe-b));
}
.t-sheet-body:last-child {
  padding-bottom: calc(24px + var(--safe-b));
}
.t-sheet-foot > * {
  flex: 1;
}
.t-sheet-dialog .t-sheet-foot {
  padding-bottom: 20px;
}
@keyframes t-up {
  from {
    transform: translateY(40px);
    opacity: 0;
  }
}
@keyframes t-in {
  from {
    opacity: 0;
  }
}
@media (prefers-reduced-motion: reduce) {
  .t-sheet[data-state='open'] {
    animation: none;
  }
}
</style>
