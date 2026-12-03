<script setup lang="ts">
import { onScopeDispose, ref } from 'vue'
import { toast } from 'vue-sonner'
import { KeyRound, Pencil, ShieldOff } from '@lucide/vue'
import { commands, events, type AiAuditRow, type AiIntegrationView, type Policy } from '@/bindings'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import AiPolicyControls from '@/components/time/AiPolicyControls.vue'
import ConfirmDialog from '@/components/time/ConfirmDialog.vue'
import { useFormat } from '@/composables/useFormat'
import { call, errorMessage } from '@/lib/ipc'

const props = defineProps<{ integration: AiIntegrationView }>()
const emit = defineEmits<{ changed: []; rotated: [token: string] }>()

const format = useFormat()
const PAGE = 20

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
async function setPolicy(policy: Policy) {
  if ((await run(() => call(commands.mcpIntegrationSetPolicy(props.integration.id, policy)))) !== undefined) emit('changed')
}

// ------------------------------------------------------------------ token, revoke
const confirmRotate = ref(false)
const confirmRevoke = ref(false)
async function rotate() {
  const token = await run(() => call(commands.mcpIntegrationRotateToken(props.integration.id)))
  if (token) {
    emit('rotated', token)
    emit('changed')
  }
}
async function revoke() {
  if ((await run(() => call(commands.mcpIntegrationRevoke(props.integration.id)))) !== undefined) emit('changed')
}

// ------------------------------------------------------------------ activity log
const showLog = ref(false)
const rows = ref<AiAuditRow[]>([])
const more = ref(false)
async function loadLog(append = false) {
  const before = append ? (rows.value[rows.value.length - 1]?.ts ?? null) : null
  const page = await run(() => call(commands.mcpAuditList(props.integration.id, before, PAGE)))
  if (!page) return
  rows.value = append ? [...rows.value, ...page] : page
  more.value = page.length === PAGE
}
function toggleLog() {
  showLog.value = !showLog.value
  if (showLog.value) void loadLog()
}
const unlisten = events.mcpActivity.listen((e) => {
  if (e.payload.integrationId === props.integration.id && showLog.value) void loadLog()
})
onScopeDispose(() => void unlisten.then((fn) => fn()))
</script>

<template>
  <Card :class="revoked() ? 'opacity-70' : ''" data-testid="integration-card">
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
      <template v-if="!revoked()">
        <AiPolicyControls :policy="integration.policy" @change="setPolicy" />
        <div v-if="integration.alwaysAllowWrite" class="flex flex-wrap items-center justify-between gap-2 rounded-md border border-amber-500/40 bg-amber-500/5 p-2 text-xs" data-testid="always-allow">
          <span>{{ $t('settings.ai.alwaysAllow') }}</span>
          <Button size="sm" variant="outline" @click="setPolicy(integration.policy)">{{ $t('settings.ai.resetAlways') }}</Button>
        </div>
        <div class="flex flex-wrap gap-2">
          <Button variant="outline" size="sm" @click="confirmRotate = true"><KeyRound /> {{ $t('settings.ai.rotate') }}</Button>
          <Button variant="outline" size="sm" class="text-destructive" @click="confirmRevoke = true"><ShieldOff /> {{ $t('settings.ai.revoke') }}</Button>
        </div>
      </template>

      <div>
        <Button variant="link" class="h-auto p-0 text-sm" :aria-expanded="showLog" @click="toggleLog">{{ $t('settings.ai.activity') }}</Button>
        <div v-if="showLog" class="mt-2 grid gap-1" data-testid="audit-log">
          <p v-if="!rows.length" class="text-xs text-muted-foreground">{{ $t('settings.ai.activityEmpty') }}</p>
          <!-- Plain text only: summaries contain names from user data. -->
          <div v-for="r in rows" :key="r.id" class="flex flex-wrap items-baseline gap-x-2 rounded border px-2 py-1 text-xs">
            <span class="text-muted-foreground">{{ when(r.ts) }}</span>
            <Badge :variant="r.category === 'read' ? 'outline' : 'secondary'" class="px-1.5 py-0">{{ $t(`settings.ai.categories.${r.category}`) }}</Badge>
            <span class="min-w-0 flex-1 break-words">{{ r.summary }}<template v-if="r.count > 1"> ({{ $t('settings.ai.count', { n: r.count }) }})</template></span>
            <span :class="r.outcome.startsWith('denied') || r.outcome === 'error' ? 'text-destructive' : 'text-muted-foreground'">{{ $te(`settings.ai.outcomes.${r.outcome}`) ? $t(`settings.ai.outcomes.${r.outcome}`) : r.outcome }}</span>
          </div>
          <div v-if="more"><Button variant="outline" size="sm" @click="loadLog(true)">{{ $t('settings.ai.more') }}</Button></div>
        </div>
      </div>
    </CardContent>
  </Card>

  <ConfirmDialog v-model:open="confirmRotate" :title="$t('settings.ai.rotateTitle')" :description="$t('settings.ai.rotateHint')" :confirm-label="$t('settings.ai.rotateConfirm')" @confirm="rotate" />
  <ConfirmDialog v-model:open="confirmRevoke" :title="$t('settings.ai.revokeTitle', { name: integration.name })" :description="$t('settings.ai.revokeHint')" :confirm-label="$t('settings.ai.revokeConfirm')" @confirm="revoke" />
</template>
