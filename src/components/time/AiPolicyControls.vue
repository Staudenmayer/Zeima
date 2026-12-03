<script setup lang="ts">
import type { Decision, Policy } from '@/bindings'
import { isLocked, withDecision, type PolicyKey } from '@/lib/mcpSetup'

const props = defineProps<{ policy: Policy; disabled?: boolean }>()
const emit = defineEmits<{ change: [policy: Policy] }>()

const KEYS: PolicyKey[] = ['read', 'write', 'delete']
const DECISIONS: Decision[] = ['allow', 'ask', 'deny']

function choose(key: PolicyKey, value: Decision) {
  if (props.disabled || isLocked(props.policy, key)) return
  emit('change', withDecision(props.policy, key, value))
}
</script>

<template>
  <div class="grid gap-2" data-testid="policy-controls">
    <div v-for="key in KEYS" :key="key" class="flex flex-wrap items-center justify-between gap-2">
      <div class="min-w-0">
        <p class="text-sm font-medium">{{ $t(`settings.ai.kinds.${key}`) }}</p>
        <p class="text-xs text-muted-foreground">{{ $t(`settings.ai.kindHint.${key}`) }}</p>
      </div>
      <div class="inline-flex rounded-md bg-muted p-0.5 text-xs" role="group" :aria-label="$t(`settings.ai.kinds.${key}`)">
        <button
          v-for="d in DECISIONS"
          :key="d"
          type="button"
          :data-testid="`${key}-${d}`"
          class="rounded px-2.5 py-1 transition-colors disabled:cursor-not-allowed disabled:opacity-50"
          :class="(isLocked(policy, key) ? 'deny' : policy[key]) === d ? 'bg-background text-foreground shadow-sm' : 'text-muted-foreground hover:text-foreground'"
          :aria-pressed="(isLocked(policy, key) ? 'deny' : policy[key]) === d"
          :disabled="disabled || isLocked(policy, key)"
          @click="choose(key, d)"
        >
          {{ $t(`settings.ai.decisions.${d}`) }}
        </button>
      </div>
    </div>
    <p v-if="policy.read === 'deny'" class="text-xs text-muted-foreground" data-testid="read-denied-note">{{ $t('settings.ai.readDenied') }}</p>
  </div>
</template>
