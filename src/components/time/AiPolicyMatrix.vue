<script setup lang="ts">
import { computed } from 'vue'
import { Check, CircleQuestionMark, X } from '@lucide/vue'
import type { Category, Decision, PolicyMatrix, PolicyPreset, Resource } from '@/bindings'
import { Button } from '@/components/ui/button'
import { useBreakpoint } from '@/composables/useBreakpoint'
import { hasHiddenNames, matchPreset, matrixView, PRESETS, DECISIONS, type CellView } from '@/lib/mcpSetup'

// The per-resource permission matrix of one integration. It only displays and reports changes; the card owns saving
// (optimistic, with rollback). Wide windows get a table with icon controls, phones one block per resource.
const props = defineProps<{ matrix: PolicyMatrix; disabled?: boolean }>()
const emit = defineEmits<{
  change: [resource: Resource, action: Category, decision: Decision]
  preset: [preset: PolicyPreset]
  resetAlways: [resource: Resource]
}>()

const { isPhone } = useBreakpoint()
const groups = computed(() => matrixView(props.matrix))
const preset = computed(() => matchPreset(props.matrix))
const hiddenNames = computed(() => hasHiddenNames(props.matrix))

const ICONS = { allow: Check, ask: CircleQuestionMark, deny: X } as const

function choose(resource: Resource, c: CellView, d: Decision) {
  if (props.disabled || c.na || c.locked) return
  emit('change', resource, c.action, d)
}
</script>

<template>
  <div class="grid gap-3" data-testid="policy-matrix">
    <div class="flex flex-wrap items-center gap-2">
      <span class="text-sm font-medium">{{ $t('settings.ai.presets.title') }}</span>
      <Button
        v-for="p in PRESETS"
        :key="p"
        type="button"
        size="sm"
        variant="outline"
        :class="preset === p ? 'bg-muted' : ''"
        :aria-pressed="preset === p"
        :disabled="disabled"
        :data-testid="`preset-${p}`"
        @click="emit('preset', p)"
      >
        {{ $t(`settings.ai.presets.${p}`) }}
      </Button>
      <span v-if="!preset" class="text-xs text-muted-foreground" data-testid="preset-custom">{{ $t('settings.ai.presets.custom') }}</span>
    </div>

    <template v-for="g in groups" :key="g.group">
      <h3 class="text-xs font-semibold tracking-wide text-muted-foreground uppercase">{{ $t(`settings.ai.groups.${g.group}`) }}</h3>

      <!-- Narrow: one block per resource, one labelled text control per action -->
      <div v-if="isPhone" class="grid gap-2" :data-testid="`blocks-${g.group}`">
        <div v-for="row in g.rows" :key="row.resource" class="grid gap-1.5 rounded-md border p-2" :data-testid="`row-${row.resource}`">
          <p class="text-sm font-medium">{{ $t(`settings.ai.resources.${row.resource}`) }}</p>
          <template v-for="c in row.cells" :key="c.action">
            <div v-if="!c.na" class="flex flex-wrap items-center justify-between gap-2">
              <span class="text-xs text-muted-foreground">{{ $t(`settings.ai.actions.${c.action}`) }}</span>
              <div class="inline-flex rounded-md bg-muted p-0.5 text-xs" role="radiogroup" :aria-label="`${$t(`settings.ai.resources.${row.resource}`)} – ${$t(`settings.ai.actions.${c.action}`)}`" :title="c.locked ? $t('settings.ai.matrix.rowReadDenied') : undefined">
                <button
                  v-for="d in DECISIONS"
                  :key="d"
                  type="button"
                  role="radio"
                  :aria-checked="c.decision === d"
                  :data-testid="`cell-${row.resource}-${c.action}-${d}`"
                  class="rounded px-2.5 py-1 transition-colors disabled:cursor-not-allowed disabled:opacity-50"
                  :class="c.decision === d ? 'bg-background text-foreground shadow-sm' : 'text-muted-foreground hover:text-foreground'"
                  :disabled="disabled || c.locked"
                  @click="choose(row.resource, c, d)"
                >
                  {{ $t(`settings.ai.decisions.${d}`) }}
                </button>
              </div>
            </div>
          </template>
          <div v-if="row.alwaysAllow" class="flex flex-wrap items-center gap-2 text-xs" data-testid="always-chip">
            <span class="rounded bg-amber-500/15 px-1.5 py-0.5 text-amber-700 dark:text-amber-400">{{ $t('settings.ai.alwaysAllowChip') }}</span>
            <Button size="sm" variant="outline" class="h-6 px-2 text-xs" :disabled="disabled" :data-testid="`reset-${row.resource}`" @click="emit('resetAlways', row.resource)">{{ $t('settings.ai.resetAlways') }}</Button>
          </div>
          <p v-if="row.cells[0].decision === 'deny'" class="text-xs text-muted-foreground" data-testid="row-denied-note">{{ $t('settings.ai.matrix.rowReadDenied') }}</p>
        </div>
      </div>

      <!-- Wide: a table, icon controls -->
      <table v-else class="w-full table-fixed text-sm" :data-testid="`table-${g.group}`">
        <colgroup>
          <col />
          <col v-for="a in ['read', 'write', 'delete']" :key="a" class="w-48" />
        </colgroup>
        <thead>
          <tr class="text-left text-xs text-muted-foreground">
            <th scope="col" class="py-1 pr-2 font-normal">{{ $t('settings.ai.matrix.resource') }}</th>
            <th v-for="a in ['read', 'write', 'delete']" :key="a" scope="col" class="px-1 py-1 text-center font-normal">{{ $t(`settings.ai.actions.${a}`) }}</th>
          </tr>
        </thead>
        <tbody>
          <tr v-for="row in g.rows" :key="row.resource" class="border-t" :data-testid="`row-${row.resource}`">
            <th scope="row" class="py-1.5 pr-2 text-left font-medium">
              {{ $t(`settings.ai.resources.${row.resource}`) }}
              <span v-if="row.cells[0].decision === 'deny'" class="block text-xs font-normal text-muted-foreground" data-testid="row-denied-note">{{ $t('settings.ai.matrix.rowReadDenied') }}</span>
            </th>
            <td v-for="c in row.cells" :key="c.action" class="px-1 py-1.5 text-center">
              <span v-if="c.na" class="text-muted-foreground" :data-testid="`na-${row.resource}-${c.action}`" :title="$t('settings.ai.matrix.na')">—</span>
              <template v-else>
                <div class="inline-flex rounded-md bg-muted p-0.5" role="radiogroup" :aria-label="`${$t(`settings.ai.resources.${row.resource}`)} – ${$t(`settings.ai.actions.${c.action}`)}`" :title="c.locked ? $t('settings.ai.matrix.rowReadDenied') : undefined">
                  <button
                    v-for="d in DECISIONS"
                    :key="d"
                    type="button"
                    role="radio"
                    :aria-checked="c.decision === d"
                    :aria-label="$t(`settings.ai.decisions.${d}`)"
                    :title="c.locked ? $t('settings.ai.matrix.rowReadDenied') : $t(`settings.ai.decisions.${d}`)"
                    :data-testid="`cell-${row.resource}-${c.action}-${d}`"
                    class="rounded p-1 transition-colors disabled:cursor-not-allowed disabled:opacity-40"
                    :class="c.decision === d ? 'bg-background shadow-sm ' + (d === 'allow' ? 'text-emerald-600' : d === 'deny' ? 'text-destructive' : 'text-amber-600') : 'text-muted-foreground hover:text-foreground'"
                    :disabled="disabled || c.locked"
                    @click="choose(row.resource, c, d)"
                  >
                    <component :is="ICONS[d]" class="size-3.5" />
                  </button>
                </div>
                <div v-if="c.action === 'write' && row.alwaysAllow" class="mt-1 flex flex-wrap items-center justify-center gap-1 text-xs" data-testid="always-chip">
                  <span class="rounded bg-amber-500/15 px-1.5 py-0.5 text-amber-700 dark:text-amber-400">{{ $t('settings.ai.alwaysAllowChip') }}</span>
                  <Button size="sm" variant="outline" class="h-6 px-2 text-xs" :disabled="disabled" :data-testid="`reset-${row.resource}`" @click="emit('resetAlways', row.resource)">{{ $t('settings.ai.resetAlways') }}</Button>
                </div>
              </template>
            </td>
          </tr>
        </tbody>
      </table>
    </template>

    <div class="grid gap-1 text-xs text-muted-foreground">
      <p>{{ $t('settings.ai.matrix.hiddenNames') }}</p>
      <p>{{ $t('settings.ai.matrix.orgRole') }}</p>
    </div>
    <p v-if="hiddenNames" class="rounded-md border border-amber-500/40 bg-amber-500/5 p-2 text-xs" data-testid="migrated-names-note">{{ $t('settings.ai.matrix.migratedAsk') }}</p>
  </div>
</template>
