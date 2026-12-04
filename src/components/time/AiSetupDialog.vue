<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { toast } from 'vue-sonner'
import { Copy } from '@lucide/vue'
import { commands, type ClientConfigPreview, type CreatedIntegration, type McpStatus, type PolicyPreset } from '@/bindings'
import { Button } from '@/components/ui/button'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { AppError, call, errorMessage } from '@/lib/ipc'
import ConfirmDialog from '@/components/time/ConfirmDialog.vue'
import { CLIENT_KINDS, DEFAULT_PRESET, PRESETS, loosened, presetMatrix, copyText, updateCommand, lineDiff, maskToken, osOf, WRITABLE, type ClientKind } from '@/lib/mcpSetup'

const props = defineProps<{ status: McpStatus | null; seed: CreatedIntegration | null; regenerate?: boolean }>()
const open = defineModel<boolean>('open', { required: true })
const emit = defineEmits<{ changed: [] }>()

const { t } = useI18n()
/** Set once the integration exists; the token in it is shown only in this dialog. */
const created = ref<CreatedIntegration | null>(null)
const busy = ref(false)
/** What a new integration starts with; applied right after it is created, before the token is shown. */
const preset = ref<PolicyPreset>(DEFAULT_PRESET)

watch(open, (isOpen) => {
  preview.value = null
  written.value = null
  created.value = isOpen ? props.seed : null
})

const client = computed(() => created.value?.integration.client as ClientKind | undefined)
const launch = computed(() =>
  created.value && props.status ? { executable: props.status.executable, endpoint: props.status.endpoint, token: created.value.token } : null,
)
/** After a regenerate the person updates an existing client: the `remove && add` form for the CLIs. */
const text = computed(() => {
  if (!client.value || !launch.value) return null
  return props.regenerate ? updateCommand(client.value, launch.value, osOf()) : { ...copyText(client.value, launch.value, osOf()), remove: null }
})
const canWrite = computed(() => !!client.value && WRITABLE.includes(client.value))

/** Starting from a looser preset than the default asks first; the default itself never does. */
const confirmKind = ref<ClientKind | null>(null)
const confirmOpen = ref(false)
const confirmText = computed(() =>
  [t('settings.ai.presets.confirmLoosen'), ...loosened(presetMatrix(DEFAULT_PRESET), presetMatrix(preset.value)).map((d) => `${t(`settings.ai.resources.${d.resource}`)} – ${t(`settings.ai.actions.${d.action}`)}: ${t(`settings.ai.decisions.${d.from}`)} → ${t(`settings.ai.decisions.${d.to}`)}`)].join(' '),
)
function choose(kind: ClientKind) {
  if (loosened(presetMatrix(DEFAULT_PRESET), presetMatrix(preset.value)).length === 0) return void pick(kind)
  confirmKind.value = kind
  confirmOpen.value = true
}

async function pick(kind: ClientKind) {
  busy.value = true
  try {
    const made = await call(commands.mcpIntegrationCreate(kind, null))
    if (preset.value !== DEFAULT_PRESET) await call(commands.mcpIntegrationApplyPreset(made.integration.id, preset.value))
    created.value = made
    emit('changed')
  } catch (err) {
    toast.error(errorMessage(err))
  } finally {
    busy.value = false
  }
}

async function copy(value: string) {
  try {
    await navigator.clipboard.writeText(value)
    toast.success(t('settings.ai.setup.copied'))
  } catch {
    toast.error(t('settings.ai.setup.copyFailed'))
  }
}

// ------------------------------------------------------------------ writing the client's file
const preview = ref<ClientConfigPreview | null>(null)
const written = ref<{ path: string; backup: string | null } | null>(null)
/** The file changed after the preview that was confirmed: nothing was written, look again. */
const changed = ref(false)

async function showPreview() {
  if (!created.value || !client.value) return
  busy.value = true
  changed.value = false
  try {
    preview.value = await call(commands.mcpClientConfigPreview(client.value, created.value.integration.id, created.value.token))
  } catch (err) {
    toast.error(errorMessage(err))
  } finally {
    busy.value = false
  }
}
const diff = computed(() => {
  const p = preview.value
  return p && created.value ? lineDiff(maskToken(p.before, created.value.token), maskToken(p.after, created.value.token)) : []
})
async function write() {
  if (!created.value || !client.value || !preview.value) return
  busy.value = true
  try {
    written.value = await call(commands.mcpClientConfigWrite(client.value, created.value.integration.id, created.value.token, preview.value.beforeHash))
    preview.value = null
  } catch (err) {
    if (err instanceof AppError && err.code === 'changed') {
      preview.value = null
      changed.value = true
    } else {
      toast.error(t('settings.ai.setup.failed') + ' ' + errorMessage(err))
    }
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <Dialog v-model:open="open">
    <DialogContent :aria-describedby="undefined" class="max-h-[90vh] overflow-y-auto sm:max-w-2xl">
      <!-- Step 1: which client -->
      <template v-if="!created">
        <DialogHeader>
          <DialogTitle>{{ $t('settings.ai.setup.pickTitle') }}</DialogTitle>
        </DialogHeader>
        <p class="text-sm text-muted-foreground">{{ $t('settings.ai.setup.pickHint') }}</p>
        <div class="grid gap-1" data-testid="setup-preset">
          <label class="text-sm font-medium" for="setup-preset-select">{{ $t('settings.ai.presets.startWith') }}</label>
          <Select v-model="preset">
            <SelectTrigger id="setup-preset-select" class="w-full" data-testid="setup-preset-select"><SelectValue /></SelectTrigger>
            <SelectContent>
              <SelectItem v-for="p in PRESETS" :key="p" :value="p">{{ $t(`settings.ai.presets.${p}`) }}</SelectItem>
            </SelectContent>
          </Select>
        </div>
        <div class="grid gap-2 sm:grid-cols-2">
          <Button v-for="k in CLIENT_KINDS" :key="k" variant="outline" class="justify-start" :disabled="busy || !status" :data-testid="`pick-${k}`" @click="choose(k)">
            {{ $t(`settings.ai.clients.${k}`) }}
          </Button>
        </div>
      </template>

      <!-- Step 2: the token-bearing setup, shown once -->
      <template v-else-if="client && text">
        <DialogHeader>
          <DialogTitle>{{ $t(regenerate ? 'settings.ai.setup.regenerateTitle' : 'settings.ai.setup.title', { client: $t(`settings.ai.clients.${client}`) }) }}</DialogTitle>
        </DialogHeader>
        <p v-if="regenerate" class="text-sm" data-testid="regenerate-hint">{{ $t('settings.ai.setup.regenerateHint') }}</p>
        <p class="rounded-md border border-amber-500/40 bg-amber-500/5 p-2 text-sm">{{ $t('settings.ai.setup.tokenOnce') }}</p>

        <section class="grid gap-2">
          <h3 class="text-sm font-medium">{{ text.kind === 'command' ? $t('settings.ai.setup.command') : $t('settings.ai.setup.json') }}</h3>
          <template v-if="regenerate && text.remove">
            <p class="text-xs text-muted-foreground" data-testid="remove-first">{{ $t('settings.ai.setup.regenerateStepRemove') }}</p>
            <pre class="overflow-auto rounded-md bg-muted p-3 font-mono text-xs break-all whitespace-pre-wrap" data-testid="setup-remove">{{ text.remove }}</pre>
            <div><Button variant="outline" size="sm" @click="copy(text.remove)"><Copy /> {{ $t('settings.ai.setup.copy') }}</Button></div>
            <p class="text-xs text-muted-foreground">{{ $t('settings.ai.setup.regenerateStepAdd') }}</p>
          </template>
          <p v-if="regenerate && text.kind === 'json'" class="text-xs text-muted-foreground">{{ $t('settings.ai.setup.regenerateSnippet') }}</p>
          <p v-if="client === 'vscode'" class="text-xs text-muted-foreground">{{ $t('settings.ai.setup.vscodeHint') }}</p>
          <p v-if="client === 'cursor'" class="text-xs text-amber-600">{{ $t('settings.ai.setup.cursorUnverified') }}</p>
          <p v-if="client === 'custom'" class="text-xs text-muted-foreground">{{ $t('settings.ai.setup.customHint') }}</p>
          <pre class="max-h-56 overflow-auto rounded-md bg-muted p-3 font-mono text-xs break-all whitespace-pre-wrap" data-testid="setup-text">{{ text.text }}</pre>
          <div><Button variant="outline" size="sm" @click="copy(text.text)"><Copy /> {{ $t('settings.ai.setup.copy') }}</Button></div>
        </section>

        <section v-if="client === 'vscode' && created" class="grid gap-2">
          <h3 class="text-sm font-medium">{{ $t('settings.ai.setup.token') }}</h3>
          <pre class="overflow-auto rounded-md bg-muted p-3 font-mono text-xs break-all whitespace-pre-wrap" data-testid="setup-token">{{ created.token }}</pre>
          <div><Button variant="outline" size="sm" @click="copy(created.token)"><Copy /> {{ $t('settings.ai.setup.copy') }}</Button></div>
        </section>

        <section v-if="canWrite" class="grid gap-2 border-t pt-4">
          <h3 class="text-sm font-medium">{{ $t('settings.ai.setup.writeTitle') }}</h3>
          <p v-if="client === 'claude_desktop'" class="text-xs text-muted-foreground">{{ $t('settings.ai.setup.restartDesktop') }}</p>
          <div v-if="written" class="grid gap-1 text-sm" data-testid="written">
            <p>{{ $t('settings.ai.setup.written', { path: written.path }) }}</p>
            <p v-if="written.backup" class="text-xs text-muted-foreground">{{ $t('settings.ai.setup.backedUp', { path: written.backup }) }}</p>
          </div>
          <template v-else-if="!preview">
            <p v-if="changed" class="text-sm text-amber-600" data-testid="file-changed">{{ $t('settings.ai.setup.changed') }}</p>
            <div><Button variant="outline" size="sm" :disabled="busy" @click="showPreview">{{ $t('settings.ai.setup.preview') }}</Button></div>
          </template>
          <template v-else-if="!preview.canWrite">
            <p class="text-sm text-destructive">{{ $t('settings.ai.setup.cannot') }}</p>
            <p class="text-xs text-muted-foreground">{{ preview.reason ? $t(`settings.ai.setup.reasons.${preview.reason}`) : '' }}</p>
          </template>
          <template v-else>
            <p class="font-mono text-xs break-all">{{ $t('settings.ai.setup.file', { path: preview.path }) }}</p>
            <p v-if="preview.entryName !== 'zeima'" class="text-xs text-muted-foreground">{{ $t('settings.ai.setup.entryOther', { name: preview.entryName }) }}</p>
            <p class="text-xs text-muted-foreground">{{ $t('settings.ai.setup.diffHint') }}</p>
            <pre class="max-h-64 overflow-auto rounded-md border p-2 font-mono text-xs" data-testid="diff"><template v-for="(l, i) in diff" :key="i"><span :class="l.kind === 'add' ? 'block bg-emerald-500/15' : l.kind === 'del' ? 'block bg-red-500/15 line-through' : 'block text-muted-foreground'">{{ l.kind === 'add' ? '+ ' : l.kind === 'del' ? '- ' : '  ' }}{{ l.text }}</span></template></pre>
            <div class="flex gap-2">
              <Button size="sm" :disabled="busy" @click="write">{{ $t('settings.ai.setup.write') }}</Button>
              <Button size="sm" variant="outline" @click="preview = null">{{ $t('common.cancel') }}</Button>
            </div>
          </template>
        </section>

        <DialogFooter>
          <Button @click="open = false">{{ $t('settings.ai.setup.done') }}</Button>
        </DialogFooter>
      </template>
    </DialogContent>
  </Dialog>
  <ConfirmDialog v-model:open="confirmOpen" :title="$t('settings.ai.presets.confirmTitle')" :description="confirmText" :confirm-label="$t('settings.ai.presets.confirmLoosenButton')" @confirm="confirmKind && pick(confirmKind)" />
</template>
