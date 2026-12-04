<script setup lang="ts">
import { onMounted, onScopeDispose, ref } from 'vue'
import { Bot, Plus, TriangleAlert } from '@lucide/vue'
import { commands, events, type AiIntegrationView, type CreatedIntegration, type McpStatus } from '@/bindings'
import { Button } from '@/components/ui/button'
import AiIntegrationCard from '@/components/time/AiIntegrationCard.vue'
import AiActivityLog from '@/components/time/AiActivityLog.vue'
import AiSetupDialog from '@/components/time/AiSetupDialog.vue'
import EmptyState from '@/components/time/EmptyState.vue'
import PageHeader from '@/components/time/PageHeader.vue'
import SettingsNav from '@/components/time/SettingsNav.vue'
import { call } from '@/lib/ipc'

definePage({ meta: { titleKey: 'nav.settings' } })

const integrations = ref<AiIntegrationView[]>([])
const status = ref<McpStatus | null>(null)
const failed = ref(false)

async function load() {
  try {
    const [list, st] = await Promise.all([call(commands.mcpIntegrationList()), call(commands.mcpStatus())])
    // Connected state comes from the status; the list is the source of the rest.
    integrations.value = list.map((i) => ({ ...i, connected: st.connected.includes(i.id) }))
    status.value = st
    failed.value = false
  } catch {
    failed.value = true
  }
}

const setupOpen = ref(false)
const seed = ref<CreatedIntegration | null>(null)
const regenerating = ref(false)
function add() {
  seed.value = null
  regenerating.value = false
  setupOpen.value = true
}
/** A regenerated token: the same setup dialog as for a new client, with the command that updates the existing one. */
function regenerated(integration: AiIntegrationView, token: string) {
  seed.value = { integration, token }
  regenerating.value = true
  setupOpen.value = true
}

onMounted(load)
const unlisten = events.mcpActivity.listen(() => void load())
onScopeDispose(() => void unlisten.then((fn) => fn()))
</script>

<template>
  <PageHeader :title="$t('nav.settings')">
    <Button @click="add"><Plus /> {{ $t('settings.ai.add') }}</Button>
  </PageHeader>
  <SettingsNav />

  <div class="grid w-full gap-4">
    <p class="text-sm text-muted-foreground">{{ $t('settings.ai.intro') }}</p>
    <div class="flex w-full items-start gap-2 rounded-md border border-amber-500/40 bg-amber-500/5 p-3 text-sm" data-testid="read-warning">
      <TriangleAlert class="mt-0.5 size-4 shrink-0 text-amber-600" />
      <p>{{ $t('settings.ai.warning') }}</p>
    </div>
    <p v-if="failed" class="text-sm text-destructive">{{ $t('settings.ai.unavailable') }}</p>
    <EmptyState v-else-if="!integrations.length" :icon="Bot" :text="$t('settings.ai.empty')">
      <Button @click="add"><Plus /> {{ $t('settings.ai.add') }}</Button>
    </EmptyState>
    <AiIntegrationCard v-for="i in integrations" :key="i.id" :integration="i" @changed="load" @regenerated="(token) => regenerated(i, token)" />
    <AiActivityLog />
  </div>

  <AiSetupDialog v-model:open="setupOpen" :status="status" :seed="seed" :regenerate="regenerating" @changed="load" />
</template>
