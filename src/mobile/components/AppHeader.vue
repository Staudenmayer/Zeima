<!-- Phone: workspace switcher, sync state, avatar. Tablet: title, date and sync state, workspace switcher. -->
<script setup lang="ts">
import { ChevronDown } from '@lucide/vue'
import { computed, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRoute } from 'vue-router'
import LogoMark from '@/components/LogoMark.vue'
import { useFormat } from '@/composables/useFormat'
import { useToday } from '@/composables/useToday'
import { isoWeek, toDateInput } from '@/lib/time'
import { useAccountStore } from '@/stores/account'
import { useOrgStore } from '@/stores/org'
import { useWorkspaceStore } from '@/stores/workspace'
import { openWorkspaces } from '../composables/sheets'
import { useIsTablet } from '../composables/useLayout'
import { useTouchNav } from '../composables/useTouchNav'
import UserButton from './UserButton.vue'

const { t } = useI18n()
const route = useRoute()
const tablet = useIsTablet()
const account = useAccountStore()
const workspaces = useWorkspaceStore()
const org = useOrgStore()
const format = useFormat()
const today = useToday()
const { items } = useTouchNav()

const title = computed(() => items.value.find((i) => i.path === route.path)?.label ?? t(route.meta.titleKey ?? 'app.name'))
const workspaceName = computed(() => (workspaces.inOrg ? workspaces.active!.name : t('touch.personal')))
const dateLine = computed(() => `${format.weekday(today.value)} ${format.shortDate(today.value)} · ${t('touch.weekNumber', { n: isoWeek(toDateInput(today.value)).week })}`)

/** From the sync status; without an account everything stays on the device. */
const sync = computed(() => {
  if (!account.status.signedIn) return { label: t('app.local'), color: '#94a3b8', full: t('app.local') }
  const s = account.syncSummary
  const full = s ? t(s.key, s.params ?? {}) : t('sync.waiting')
  const label = s?.key === 'sync.synced' ? t('touch.synced') : full
  const color = s?.problem ? '#f59e0b' : s?.key === 'sync.synced' ? '#15803d' : '#94a3b8'
  return { label, color, full }
})

watch(
  () => [workspaces.inOrg, account.status.signedIn],
  () => {
    if (account.status.signedIn) void org.loadOrgs().catch(() => {})
  },
  { immediate: true },
)
</script>

<template>
  <header class="t-header" :class="{ 't-header-tablet': tablet }">
    <template v-if="!tablet">
      <button type="button" class="t-ws" :aria-label="`${$t('app.switchWorkspace')}: ${workspaceName}`" @click="openWorkspaces">
        <LogoMark class="size-7" />
        <span class="truncate text-lg font-semibold">{{ workspaceName }}</span>
        <ChevronDown :size="18" class="t-mut flex-none" />
      </button>
      <h1 class="sr-only">{{ title }}</h1>
      <!-- Without room for the whole label it wraps out of sight and only the dot stays. -->
      <span class="t-sync t-mut" role="status" :title="sync.full">
        <span class="flex h-5 items-center"><span class="size-2 flex-none rounded-full" :style="{ background: sync.color }" /></span>
        <span class="whitespace-nowrap">{{ sync.label }}</span>
      </span>
      <UserButton :size="44" />
    </template>
    <template v-else>
      <div class="min-w-0 flex-1">
        <h1 class="truncate text-[26px] leading-8 font-semibold">{{ title }}</h1>
        <p class="t-mut flex items-center gap-2 text-[13px]">
          <span>{{ dateLine }}</span>
          <span aria-hidden="true">·</span>
          <span class="flex min-w-0 items-center gap-1.5" role="status" :title="sync.full">
            <span class="size-2 flex-none rounded-full" :style="{ background: sync.color }" />
            <span class="truncate">{{ sync.label }}</span>
          </span>
        </p>
      </div>
      <button type="button" class="t-ws t-ws-pill" :aria-label="`${$t('app.switchWorkspace')}: ${workspaceName}`" @click="openWorkspaces">
        <span class="t-initial">{{ workspaceName.charAt(0).toUpperCase() }}</span>
        <span class="truncate text-sm font-semibold">{{ workspaceName }}</span>
        <ChevronDown :size="16" class="t-mut flex-none" />
      </button>
    </template>
  </header>
</template>

<style scoped>
.t-header {
  display: flex;
  flex: none;
  align-items: center;
  gap: 12px;
  min-height: calc(60px + var(--safe-t));
  padding: var(--safe-t) calc(16px + var(--safe-r)) 0 calc(16px + var(--safe-l));
}
.t-header-tablet {
  min-height: calc(80px + var(--safe-t));
  padding-left: 24px;
  padding-right: calc(24px + var(--safe-r));
  border-bottom: 1px solid var(--t-bd);
}
/* Takes what the workspace name leaves. */
.t-sync {
  display: flex;
  flex: 1 1 0;
  min-width: 8px;
  height: 20px;
  flex-wrap: wrap;
  justify-content: flex-end;
  column-gap: 6px;
  overflow: hidden;
  font-size: 13px;
  line-height: 20px;
}
.t-ws {
  display: flex;
  min-width: 0;
  min-height: 44px;
  align-items: center;
  gap: 10px;
}
.t-ws-pill {
  max-width: 40%;
  min-height: 48px;
  padding: 0 14px 0 6px;
  border: 1px solid var(--t-bd);
  border-radius: 999px;
}
.t-initial {
  display: grid;
  flex: none;
  place-items: center;
  width: 36px;
  height: 36px;
  border-radius: 999px;
  background: var(--t-card);
  font-weight: 600;
}
</style>
