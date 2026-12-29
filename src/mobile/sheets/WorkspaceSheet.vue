<script setup lang="ts">
import { Check } from '@lucide/vue'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { useWorkspaceStore } from '@/stores/workspace'
import BottomSheet from '../components/BottomSheet.vue'
import { sheets } from '../composables/sheets'
import { run } from '../composables/toast'

const { t } = useI18n()
const workspaces = useWorkspaceStore()
const open = computed({ get: () => sheets.workspace, set: (v) => (sheets.workspace = v) })

async function pick(id: string, active: boolean) {
  open.value = false
  if (!active) await run(() => workspaces.switchTo(id))
}
</script>

<template>
  <BottomSheet v-model:open="open" :title="t('touch.workspaces')" :width="440">
    <ul class="grid gap-2">
      <li v-for="w in workspaces.all" :key="w.id">
        <button type="button" class="t-card flex min-h-16 w-full items-center gap-3 !p-3 text-left" :aria-current="w.active || undefined" @click="pick(w.id, w.active)">
          <span class="grid size-11 flex-none place-items-center rounded-xl font-semibold text-white" :style="{ background: w.kind === 'org' ? '#2563eb' : '#0f766e' }">
            {{ (w.kind === 'org' ? w.name : t('touch.personal')).charAt(0).toUpperCase() }}
          </span>
          <span class="min-w-0 flex-1">
            <span class="block truncate font-semibold">{{ w.kind === 'org' ? w.name : t('touch.personal') }}</span>
            <span class="t-mut block truncate text-sm">{{ t(w.kind === 'org' ? 'touch.organization' : 'touch.personalSub') }}</span>
          </span>
          <Check v-if="w.active" :size="20" style="color: var(--t-pri)" />
        </button>
      </li>
    </ul>
  </BottomSheet>
</template>
