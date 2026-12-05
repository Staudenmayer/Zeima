<script setup lang="ts">
import { computed, onMounted, onScopeDispose, ref, watch } from 'vue'
import { ChevronRight } from '@lucide/vue'
import { toast } from 'vue-sonner'
import { useI18n } from 'vue-i18n'
import { commands, events, type AiAuditClient, type AiAuditRow } from '@/bindings'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { useBreakpoint } from '@/composables/useBreakpoint'
import { useFormat } from '@/composables/useFormat'
import { call, errorMessage } from '@/lib/ipc'
import { ALL, OUTCOMES, auditBadge, auditClientName, auditClientOptions, auditFilterArgs, trailing } from '@/lib/mcpSetup'

/** The global, permanent activity log of all AI clients, deleted ones included. */
const PAGE = 20
const format = useFormat()
const { t } = useI18n()
const { isPhone } = useBreakpoint()

const when = (ms: number) => `${format.shortDate(ms)} ${format.time(ms)}`
const client = ref(ALL)
const outcome = ref(ALL)
const clients = ref<AiAuditClient[]>([])
const rows = ref<AiAuditRow[]>([])
const more = ref(false)
const total = ref(0)
const open = ref(false)
const bodyId = 'ai-activity-log'

const clientOptions = computed(() => auditClientOptions(clients.value, t('settings.ai.unknownClient'), t('settings.ai.deletedClient')))
const expanded = computed(() => open.value && total.value > 0)

async function load(append = false) {
  const { integrationId, outcome: oc } = auditFilterArgs(client.value, outcome.value)
  const last = append ? rows.value[rows.value.length - 1] : undefined
  // A refresh keeps what the person has already paged through.
  const limit = append ? PAGE : Math.max(PAGE, rows.value.length)
  try {
    const [count, cl, page] = await Promise.all([
      call(commands.mcpAuditCount(integrationId, oc)),
      call(commands.mcpAuditClients()),
      open.value || append ? call(commands.mcpAuditList(integrationId, oc, last?.ts ?? null, last?.id ?? null, limit)) : Promise.resolve(null),
    ])
    total.value = count ?? 0
    clients.value = cl
    if (page) {
      rows.value = append ? [...rows.value, ...page] : page
      more.value = page.length === limit
    }
  } catch (err) {
    toast.error(errorMessage(err))
  }
}
function toggle() {
  if (!total.value) return
  open.value = !open.value
  if (open.value) void load()
}
// A changed filter starts the list again; the total follows the filter.
watch([client, outcome], () => {
  rows.value = []
  void load()
})
onMounted(() => void load())
// Activity events can come in bursts (a looping client): refresh once after they stop for a second.
const refresh = trailing(() => void load(), 1000)
const unlisten = events.mcpActivity.listen(refresh)
onScopeDispose(() => {
  refresh.cancel()
  void unlisten.then((fn) => fn())
})

const outcomeLabel = (o: string) => (o in outcomeKeys ? t(`settings.ai.outcomes.${o}`) : o)
const outcomeKeys = Object.fromEntries(OUTCOMES.map((o) => [o, true]))
const isDeleted = (r: AiAuditRow) => !r.integrationExists
</script>

<template>
  <section class="grid w-full gap-2" data-testid="ai-activity">
    <p class="text-xs text-muted-foreground">{{ $t('settings.ai.activityHint') }}</p>
    <div class="flex w-full flex-wrap items-end gap-2" data-testid="audit-filters">
      <div class="grid gap-1">
        <label class="text-xs text-muted-foreground" for="audit-client">{{ $t('settings.ai.filterClient') }}</label>
        <Select v-model="client">
          <SelectTrigger id="audit-client" class="w-52" data-testid="audit-client"><SelectValue /></SelectTrigger>
          <SelectContent>
            <SelectItem :value="ALL">{{ $t('settings.ai.filterAll') }}</SelectItem>
            <SelectItem v-for="c in clientOptions" :key="c.value" :value="c.value">{{ c.label }}</SelectItem>
          </SelectContent>
        </Select>
      </div>
      <div class="grid gap-1">
        <label class="text-xs text-muted-foreground" for="audit-outcome">{{ $t('settings.ai.filterOutcome') }}</label>
        <Select v-model="outcome">
          <SelectTrigger id="audit-outcome" class="w-52" data-testid="audit-outcome"><SelectValue /></SelectTrigger>
          <SelectContent>
            <SelectItem :value="ALL">{{ $t('settings.ai.filterAll') }}</SelectItem>
            <SelectItem v-for="o in OUTCOMES" :key="o" :value="o">{{ $t(`settings.ai.outcomes.${o}`) }}</SelectItem>
          </SelectContent>
        </Select>
      </div>
    </div>

    <!-- One bordered box: the toggle is its header, the rows and "load more" sit inside it. -->
    <div class="w-full overflow-hidden rounded-md border" data-testid="audit-box">
      <button
        type="button"
        class="flex w-full items-center gap-2 px-3 py-2 text-left text-sm font-medium transition-colors hover:bg-accent hover:text-accent-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring disabled:pointer-events-none disabled:opacity-60"
        :class="expanded ? 'border-b' : ''"
        :aria-expanded="expanded"
        :aria-controls="bodyId"
        :disabled="total === 0"
        data-testid="audit-toggle"
        @click="toggle"
      >
        <ChevronRight class="size-4 shrink-0 transition-transform" :class="expanded ? 'rotate-90' : ''" aria-hidden="true" />
        <span>{{ $t('settings.ai.activity') }}</span>
        <span class="ml-auto text-xs font-normal text-muted-foreground" data-testid="audit-count">{{ $t('settings.ai.activityCount', { n: total }, total) }}</span>
      </button>
      <div v-if="expanded" :id="bodyId" class="grid gap-1 px-3 py-2" data-testid="audit-log">
        <div class="hidden grid-cols-[9rem_10rem_12rem_9rem_minmax(0,1fr)] gap-x-2 px-2 text-xs font-medium text-muted-foreground md:grid">
          <span>{{ $t('settings.ai.columns.time') }}</span><span>{{ $t('settings.ai.columns.client') }}</span><span>{{ $t('settings.ai.columns.what') }}</span><span>{{ $t('settings.ai.columns.outcome') }}</span><span>{{ $t('settings.ai.columns.summary') }}</span>
        </div>
        <!-- Plain text only: summaries and names contain user data. -->
        <div v-for="r in rows" :key="r.id" class="flex w-full flex-wrap items-baseline gap-x-2 gap-y-1 rounded border px-2 py-1 text-xs md:grid md:grid-cols-[9rem_10rem_12rem_9rem_minmax(0,1fr)]" data-testid="audit-row">
          <span class="text-muted-foreground">{{ when(r.ts) }}</span>
          <span class="min-w-0 break-words font-medium" data-testid="audit-client-name">
            {{ auditClientName(r, $t('settings.ai.unknownClient')) }}
            <Badge v-if="isDeleted(r)" variant="outline" class="ml-1 px-1.5 py-0 font-normal text-muted-foreground" data-testid="audit-deleted">{{ $t('settings.ai.deletedClient') }}</Badge>
          </span>
          <span>
            <Badge :variant="auditBadge(r).action === 'read' ? 'outline' : 'secondary'" class="px-1.5 py-0" data-testid="audit-badge">
              <template v-if="auditBadge(r).resource">{{ $t(`settings.ai.resources.${auditBadge(r).resource}`) }} · </template>{{ $t(`settings.ai.actions.${auditBadge(r).action}`) }}
            </Badge>
          </span>
          <span :class="r.outcome.startsWith('denied') || r.outcome === 'error' ? 'text-destructive' : 'text-muted-foreground'">{{ outcomeLabel(r.outcome) }}</span>
          <span class="min-w-0 flex-1 break-words">{{ r.summary }}<template v-if="r.count > 1"> ({{ $t('settings.ai.count', { n: r.count }) }})</template></span>
        </div>
        <div v-if="more" class="pt-1"><Button variant="outline" size="sm" :class="isPhone ? 'w-full' : ''" @click="load(true)">{{ $t('settings.ai.more') }}</Button></div>
      </div>
    </div>
  </section>
</template>
