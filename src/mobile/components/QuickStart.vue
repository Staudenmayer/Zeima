<!-- Templates: tap starts the timer, press and hold (or the menu key) edits. -->
<script setup lang="ts">
import { Plus } from '@lucide/vue'
import { openTemplate } from '../composables/sheets'
import { useEntryView } from '../composables/useEntryView'
import { useTemplates } from '../composables/useTemplates'
import { useTimerActions } from '../composables/useTimerActions'
import { vLongPress } from '../directives/longPress'

const view = useEntryView()
const { templates } = useTemplates()
const { start } = useTimerActions()
</script>

<template>
  <section aria-labelledby="t-quick">
    <h2 id="t-quick" class="t-h2 mb-2">{{ $t('touch.quickStart') }}</h2>
    <div class="t-quick">
      <button
        v-for="tpl in templates"
        :key="tpl.id"
        v-long-press="() => openTemplate(tpl)"
        type="button"
        class="t-tile"
        :aria-label="`${$t('touch.startTimer')}: ${view.title(tpl)}`"
        aria-description="Shift+F10"
        @click="start(tpl)"
      >
        <span class="flex items-center gap-2">
          <span class="t-dot" :style="{ background: view.color(tpl) }" />
          <span class="truncate text-sm font-semibold">{{ view.activityName(tpl.activityId) }}</span>
        </span>
        <span class="t-mut block truncate text-sm">{{ view.projectName(tpl.projectId) }}</span>
      </button>
      <button type="button" class="t-tile t-tile-new" @click="openTemplate(null)">
        <Plus :size="20" />
        <span class="text-sm">{{ $t('touch.newTemplate') }}</span>
      </button>
    </div>
  </section>
</template>

<style scoped>
.t-quick {
  display: flex;
  gap: 10px;
  overflow-x: auto;
  scroll-snap-type: x proximity;
  scrollbar-width: none;
  margin: 0 -16px;
  padding: 0 16px;
  scroll-padding: 0 16px;
}
.t-tile {
  flex: none;
  width: 164px;
  min-height: 76px;
  padding: 12px 14px;
  border: 1px solid var(--t-bd);
  border-radius: 16px;
  text-align: left;
  scroll-snap-align: start;
  user-select: none;
  -webkit-touch-callout: none;
}
.t-tile-new {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 4px;
  border-style: dashed;
  color: var(--t-mut);
}
</style>
