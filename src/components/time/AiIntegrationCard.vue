<script setup lang="ts">
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { toast } from 'vue-sonner'
import { KeyRound, Pencil, Trash2 } from '@lucide/vue'
import { commands, type AiIntegrationView, type Category, type Decision, type PolicyMatrix, type PolicyPreset, type Resource } from '@/bindings'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import AiPolicyMatrix from '@/components/time/AiPolicyMatrix.vue'
import ConfirmDialog from '@/components/time/ConfirmDialog.vue'
import { useFormat } from '@/composables/useFormat'
import { call, errorMessage } from '@/lib/ipc'
import { cellNeedsConfirm, cellOf, loosened, presetMatrix, removeCommand, withCell, withoutAlwaysAllow } from '@/lib/mcpSetup'

const props = defineProps<{ integration: AiIntegrationView }>()
const emit = defineEmits<{ changed: []; regenerated: [token: string] }>()

const format = useFormat()
const { t } = useI18n()

const revoked = () => props.integration.revokedAt != null
const when = (ms: number) => `${format.shortDate(ms)} ${format.time(ms)}`

async function run<T>(action: () => Promise<T>): Promise<T | undefined> {
  try {
    return await action()
  } catch (err) {
    toast.error(errorMessage(err))
  }
}

// ------------------------------------------------------------------ name
const editing = ref(false)
const draft = ref('')
function startRename() {
  draft.value = props.integration.name
  editing.value = true
}
async function saveName() {
  const name = draft.value.trim()
  editing.value = false
  if (!name || name === props.integration.name) return
  if ((await run(() => call(commands.mcpIntegrationRename(props.integration.id, name)))) !== undefined) emit('changed')
}

// ------------------------------------------------------------------ permissions
// Optimistic: the matrix shown is the person's change at once; the list reload replaces it, an error rolls it back.
const pending = ref<PolicyMatrix | null>(null)
const matrix = () => pending.value ?? props.integration.policy
watch(() => props.integration.policy, () => (pending.value = null))

async function save(next: PolicyMatrix, action: () => Promise<unknown>) {
  pending.value = next
  if ((await run(action)) === undefined) pending.value = null
  else emit('changed')
}
const doSetCell = (resource: Resource, action: Category, decision: Decision) => {
  const next = withCell(matrix(), resource, action, decision)
  return save(next, () => call(commands.mcpIntegrationSetPolicy(props.integration.id, next)))
}
const doApplyPreset = (preset: PolicyPreset) =>
  save(presetMatrix(preset), () => call(commands.mcpIntegrationApplyPreset(props.integration.id, preset)))

// Loosening asks first: a preset that makes any cell more permissive, or one write/delete cell set to allow.
const confirmLoosen = ref(false)
const loosenText = ref('')
let afterConfirm: (() => unknown) | null = null
function ask(lines: string[], go: () => unknown) {
  loosenText.value = `${t('settings.ai.presets.confirmLoosen')} ${lines.join('; ')}`
  afterConfirm = go
  confirmLoosen.value = true
}
const label = (r: Resource, a: Category) => `${t(`settings.ai.resources.${r}`)} – ${t(`settings.ai.actions.${a}`)}`
function setCell(resource: Resource, action: Category, decision: Decision) {
  if (!cellNeedsConfirm(matrix(), resource, action, decision)) return doSetCell(resource, action, decision)
  const from = cellOf(matrix(), resource)[action]
  ask([`${label(resource, action)}: ${t(`settings.ai.decisions.${from}`)} → ${t(`settings.ai.decisions.${decision}`)}`], () => doSetCell(resource, action, decision))
}
function applyPreset(preset: PolicyPreset) {
  const diff = loosened(matrix(), presetMatrix(preset))
  if (!diff.length) return doApplyPreset(preset)
  ask(diff.map((d) => `${label(d.resource, d.action)}: ${t(`settings.ai.decisions.${d.from}`)} → ${t(`settings.ai.decisions.${d.to}`)}`), () => doApplyPreset(preset))
}
const resetAlways = (resource: Resource) =>
  save(withoutAlwaysAllow(matrix(), resource), () => call(commands.mcpIntegrationResetAlwaysAllow(props.integration.id, resource)))

// ------------------------------------------------------------------ regenerate, delete
const confirmRegenerate = ref(false)
const confirmDelete = ref(false)
/** New token (the old one stops at once); the page then shows the command that updates the AI client. */
async function regenerate() {
  const token = await run(() => call(commands.mcpIntegrationRegenerate(props.integration.id)))
  if (token) {
    emit('regenerated', token)
    emit('changed')
  }
}

/** Removes the integration (its activity log stays); the client's own configuration stays, so the dialog says how to clean it. */
async function remove() {
  if ((await run(() => call(commands.mcpIntegrationDelete(props.integration.id)))) !== undefined) emit('changed')
}
const deleteHint = () => {
  const cmd = removeCommand(props.integration.client)
  return cmd
    ? t('settings.ai.deleteHintCommand', { cmd })
    : t('settings.ai.deleteHintManual')
}

</script>

<template>
  <Card :class="['w-full', revoked() ? 'opacity-70' : '']" data-testid="integration-card">
    <CardHeader class="gap-2">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <div class="flex min-w-0 items-center gap-2">
          <form v-if="editing" class="flex items-center gap-2" @submit.prevent="saveName">
            <Input v-model="draft" class="h-8 w-56" maxlength="60" :aria-label="$t('settings.ai.name')" autofocus @keydown.esc="editing = false" />
            <Button type="submit" size="sm">{{ $t('common.save') }}</Button>
          </form>
          <template v-else>
            <CardTitle class="truncate">{{ integration.name }}</CardTitle>
            <Button v-if="!revoked()" variant="ghost" size="icon-sm" :aria-label="$t('settings.ai.rename')" @click="startRename"><Pencil /></Button>
          </template>
        </div>
        <Badge v-if="revoked()" variant="destructive">{{ $t('settings.ai.status.revoked') }}</Badge>
        <Badge v-else-if="integration.connected" class="bg-emerald-600 text-white">{{ $t('settings.ai.status.connected') }}</Badge>
        <Badge v-else variant="outline">{{ $t('settings.ai.status.idle') }}</Badge>
      </div>
      <p class="text-xs text-muted-foreground">
        {{ $t(`settings.ai.clients.${integration.client}`) }} ·
        {{ integration.lastUsedAt ? $t('settings.ai.status.lastUsed', { when: when(integration.lastUsedAt) }) : $t('settings.ai.status.neverUsed') }} ·
        {{ $t('settings.ai.status.created', { when: format.shortDate(integration.createdAt) }) }}
      </p>
    </CardHeader>
    <CardContent class="grid gap-4">
      <AiPolicyMatrix v-if="!revoked()" :matrix="matrix()" @change="setCell" @preset="applyPreset" @reset-always="resetAlways" />
      <p v-else class="text-sm text-muted-foreground" data-testid="revoked-hint">{{ $t('settings.ai.revokedHint') }}</p>
      <div class="flex flex-wrap gap-2">
        <Button variant="outline" size="sm" data-testid="integration-regenerate" @click="confirmRegenerate = true"><KeyRound /> {{ $t('settings.ai.regenerate') }}</Button>
        <Button variant="outline" size="sm" class="text-destructive" data-testid="integration-delete" @click="confirmDelete = true"><Trash2 /> {{ $t('settings.ai.delete') }}</Button>
      </div>
    </CardContent>
  </Card>

  <ConfirmDialog v-model:open="confirmLoosen" :title="$t('settings.ai.presets.confirmTitle')" :description="loosenText" :confirm-label="$t('settings.ai.presets.confirmLoosenButton')" @confirm="afterConfirm?.()" />
  <ConfirmDialog v-model:open="confirmRegenerate" :title="$t('settings.ai.regenerateTitle', { name: integration.name })" :description="$t('settings.ai.regenerateHint')" :confirm-label="$t('settings.ai.regenerateConfirm')" @confirm="regenerate" />
  <ConfirmDialog v-model:open="confirmDelete" :title="$t('settings.ai.deleteTitle', { name: integration.name })" :description="`${$t('settings.ai.deleteHint')} ${deleteHint()}`" :confirm-label="$t('settings.ai.deleteConfirm')" @confirm="remove" />
</template>
