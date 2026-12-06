<script setup lang="ts">
import { nextTick, onMounted, onScopeDispose, ref, watch } from 'vue'
import type { ApprovalAnswer, ApprovalRequest } from '@/bindings'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { alsoNeeds, detailLabelKey } from '@/lib/mcpSetup'

// What the approval window shows for the request on screen. Everything from the request is plain text (never v-html):
// names and notes in it come from user data. The page owns the commands; this only displays and asks.
const props = defineProps<{
  request: ApprovalRequest
  /** Requests waiting behind this one. */
  waiting: number
  seconds: number
  /** The arming delay is over: before that the backend refuses an approval anyway (a denial is always possible). */
  armed: boolean
}>()
const emit = defineEmits<{ answer: [answer: ApprovalAnswer] }>()

const deny = ref<{ $el?: HTMLElement } | null>(null)

/** Deny is the focused default, so a stray Enter can only deny. */
function focusDeny() {
  void nextTick(() => deny.value?.$el?.focus())
}
watch(() => props.request.id, focusDeny)

function onKey(e: KeyboardEvent) {
  if (e.key === 'Escape') {
    e.preventDefault()
    emit('answer', 'deny')
  } else if (e.key === 'Enter') {
    // Enter on a focused button is that button's click; anywhere else it must not answer anything.
    if (!(e.target instanceof HTMLButtonElement)) e.preventDefault()
  }
}
onMounted(() => {
  window.addEventListener('keydown', onKey)
  focusDeny()
})
onScopeDispose(() => window.removeEventListener('keydown', onKey))
</script>

<template>
  <div class="flex h-full flex-col gap-3 bg-popover p-4 text-popover-foreground">
    <div class="flex items-center justify-between gap-2">
      <h1 class="text-sm font-semibold">{{ $t('aiApproval.title') }}</h1>
      <div class="flex items-center gap-1.5">
      <Badge variant="outline" data-testid="resource">{{ $t(`settings.ai.resources.${request.resource}`) }}</Badge>
      <Badge
        data-testid="category"
        :variant="request.category === 'read' ? 'outline' : 'default'"
        :class="request.category === 'delete' ? 'border-transparent bg-red-600 text-white' : request.category === 'write' ? 'border-transparent bg-amber-500 text-black' : ''"
      >
        {{ $t(`aiApproval.categories.${request.category}`) }}
      </Badge>
      </div>
    </div>
    <p class="text-sm text-muted-foreground" data-testid="from">{{ $t('aiApproval.from', { name: request.integrationName }) }}</p>
    <p class="text-base font-medium break-words whitespace-pre-wrap" data-testid="summary">{{ request.summary }}</p>
    <p v-if="request.also.length" class="text-xs text-muted-foreground" data-testid="also">
      {{ $t('aiApproval.also') }}
      {{ alsoNeeds(request.also).map((p) => $t('aiApproval.alsoItem', { action: $t(`aiApproval.alsoActions.${p.action}`), resource: $t(`aiApproval.alsoResources.${p.resource}`) })).join(', ') }}
    </p>
    <ul v-if="request.details.length" class="min-h-0 flex-1 space-y-1 overflow-y-auto rounded-md border p-2 text-xs" data-testid="details">
      <li v-for="(d, i) in request.details" :key="i" class="break-words whitespace-pre-wrap">
        <span class="text-muted-foreground">{{ detailLabelKey(d.label) ? $t(`aiApproval.detailLabels.${detailLabelKey(d.label)}`) : d.label }}:</span> {{ d.value }}
      </li>
    </ul>
    <div v-else class="flex-1" />
    <p class="text-xs text-muted-foreground" data-testid="workspace">{{ $t('aiApproval.workspace', { name: request.workspaceName }) }}</p>
    <p class="text-xs text-muted-foreground">
      <span data-testid="countdown">{{ $t('aiApproval.expires', { seconds }) }}</span>
      <span v-if="waiting > 0" data-testid="queue"> · {{ $t('aiApproval.waiting', { count: waiting }) }}</span>
    </p>
    <div class="flex flex-wrap justify-end gap-2">
      <Button v-if="request.alwaysAllowOffered && request.category === 'write'" class="h-auto basis-full whitespace-normal" variant="ghost" size="sm" :disabled="!armed" data-testid="always" @click="emit('answer', 'alwaysAllow')">
        {{ $t('aiApproval.alwaysAllow', { name: request.integrationName }) }}
      </Button>
      <Button ref="deny" variant="outline" data-testid="deny" @click="emit('answer', 'deny')">{{ $t('aiApproval.deny') }}</Button>
      <Button :disabled="!armed" data-testid="allow" @click="emit('answer', 'allow')">{{ $t('aiApproval.allow') }}</Button>
    </div>
  </div>
</template>
