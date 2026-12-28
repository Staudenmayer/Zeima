<!-- "Account & settings": profile, preferences and rows to the sub-pages. A page on phone, a dialog on tablet. -->
<script setup lang="ts">
import { ArrowLeft, Briefcase, Download, FolderKanban, Info, RefreshCw, Wand2 } from '@lucide/vue'
import { useColorMode } from '@vueuse/core'
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import type { AppSettings } from '@/bindings'
import { PRESENCE_COLORS } from '@/lib/presence'
import { applyLocale } from '@/plugins/i18n'
import { useAccountStore } from '@/stores/account'
import { useOrgStore } from '@/stores/org'
import { useSettingsStore } from '@/stores/settings'
import { useSetupStore } from '@/stores/setup'
import { useWorkspaceStore } from '@/stores/workspace'
import NavRow from '../components/NavRow.vue'
import SegmentedControl from '../components/SegmentedControl.vue'
import ToggleRow from '../components/ToggleRow.vue'
import { backStack } from '../composables/backStack'
import { run } from '../composables/toast'
import AboutPanel from './AboutPanel.vue'
import CatalogPanel from './CatalogPanel.vue'
import DataPanel from './DataPanel.vue'
import SyncPanel from './SyncPanel.vue'
import WorkPanel from './WorkPanel.vue'

/** `standalone`: the page shows its own title and way back; a dialog has both already. */
defineProps<{ standalone?: boolean }>()
const emit = defineEmits<{ leave: [] }>()

const { t } = useI18n()
const account = useAccountStore()
const org = useOrgStore()
const settings = useSettingsStore()
const setup = useSetupStore()
const workspaces = useWorkspaceStore()

type View = 'main' | 'sync' | 'work' | 'catalog' | 'data' | 'about'
const view = ref<View>('main')
const panels = { sync: SyncPanel, work: WorkPanel, catalog: CatalogPanel, data: DataPanel, about: AboutPanel }
const titles = computed(() => ({
  main: t('touch.account.title'),
  sync: t('account.accountAndSync'),
  work: t('work.title'),
  catalog: t('touch.account.catalog'),
  data: t('settings.data.exportTitle'),
  about: t('settings.about'),
}))

const root = ref<HTMLElement | null>(null)
watch(view, () => root.value?.closest('.t-main, .t-sheet-body')?.scrollTo({ top: 0 }))

// Android's back leaves a sub-page first.
let release: (() => void) | undefined
watch(view, (v, old) => {
  if (v === 'main') {
    release?.()
    release = undefined
  } else if (old === 'main') release = backStack().push(() => (view.value = 'main'))
})
onBeforeUnmount(() => release?.())
onMounted(async () => {
  await account.load()
  if (workspaces.inOrg && workspaces.active?.orgId) await org.loadGlance(workspaces.active.orgId).catch(() => {})
})

const name = computed(() => account.status.user?.name || account.status.user?.email || t('app.localUser'))
const sub = computed(() =>
  account.status.signedIn ? (workspaces.inOrg ? workspaces.active!.name : (account.status.user?.email ?? t('touch.personal'))) : t('account.localSub'),
)
const presence = computed(() => {
  if (!workspaces.inOrg) return null
  const state = org.presence.find((p) => p.userId === org.myId)?.state ?? 'offline'
  return { color: PRESENCE_COLORS[state], label: state === 'offline' ? t('org.offline') : t(`org.presenceStates.${state}`) }
})

const colorMode = useColorMode({ emitAuto: true })
const save = (change: Partial<AppSettings>) => run(() => settings.save({ ...settings.settings!, ...change }))
const clock24 = computed({ get: () => !settings.hour12, set: (v) => void save({ timeFormat: v ? 'h24' : 'h12' }) })
const sharePresence = computed({ get: () => settings.settings?.shareProjectPresence ?? false, set: (v) => void save({ shareProjectPresence: v }) })
async function setLanguage(e: Event) {
  const locale = (e.target as HTMLSelectElement).value || null
  applyLocale(locale)
  await save({ locale })
}
function runSetup() {
  emit('leave')
  setup.run()
}
</script>

<template>
  <div ref="root" class="grid grid-cols-[minmax(0,1fr)] gap-5">
    <div v-if="standalone || view !== 'main'" class="-mb-1 flex items-center gap-2">
      <button type="button" class="t-icon-btn -ml-2" :aria-label="t('setup.back')" @click="view === 'main' ? emit('leave') : (view = 'main')">
        <ArrowLeft :size="22" />
      </button>
      <h2 class="min-w-0 text-xl font-semibold break-words">{{ titles[view] }}</h2>
    </div>

    <component :is="panels[view]" v-if="view !== 'main'" />

    <template v-else>
      <button type="button" class="flex w-full items-center gap-3.5 rounded-[20px] p-4 text-left" style="background: var(--t-card)" @click="view = 'sync'">
        <span class="relative grid size-14 flex-none place-items-center rounded-full text-lg font-semibold" style="background: var(--t-bg)">
          <img v-if="org.myAvatar" :src="org.myAvatar" alt="" class="size-full rounded-full object-cover" />
          <template v-else>{{ name.charAt(0).toUpperCase() }}</template>
          <span v-if="presence" class="absolute right-0 bottom-0 size-4 rounded-full" :style="{ background: presence.color, border: '3px solid var(--t-card)' }" />
        </span>
        <span class="min-w-0 flex-1">
          <span class="block truncate text-[17px] font-semibold">{{ name }}</span>
          <span class="t-mut block text-sm">{{ sub }}</span>
          <span v-if="presence" class="flex items-center gap-1.5 text-sm font-medium">
            <span class="size-2 rounded-full" :style="{ background: presence.color }" />{{ presence.label }}
          </span>
        </span>
      </button>

      <section :aria-label="t('touch.account.preferences')" class="grid gap-3">
        <h3 class="t-h2">{{ t('touch.account.preferences') }}</h3>
        <div>
          <div class="t-mut mb-1 text-sm">{{ t('settings.theme') }}</div>
          <SegmentedControl
            v-model="colorMode"
            :label="t('settings.theme')"
            :options="[{ value: 'auto', label: t('settings.themes.system') }, { value: 'light', label: t('settings.themes.light') }, { value: 'dark', label: t('settings.themes.dark') }]"
          />
        </div>
        <label class="block">
          <span class="t-mut mb-1 block text-sm">{{ t('settings.language') }}</span>
          <select class="t-input" :value="settings.settings?.locale ?? ''" @change="setLanguage">
            <option value="">{{ t('settings.languageSystem') }}</option>
            <option value="en">English</option>
            <option value="de">Deutsch</option>
          </select>
        </label>
        <div>
          <ToggleRow v-model="clock24" :label="t('touch.account.clock24')" :hint="t('touch.account.clock24Hint')" />
          <ToggleRow v-if="account.status.signedIn && workspaces.inOrg" v-model="sharePresence" :label="t('settings.sharePresence')" :hint="t('settings.sharePresenceHint')" />
        </div>
      </section>

      <nav class="t-card !py-1" :aria-label="t('nav.settings')">
        <NavRow :icon="RefreshCw" :label="t('account.accountAndSync')" :sub="account.status.signedIn ? (account.status.serverUrl ?? '') : t('app.local')" @click="view = 'sync'" />
        <NavRow :icon="Briefcase" :label="t('work.title')" :sub="t('work.country')" @click="view = 'work'" />
        <NavRow :icon="FolderKanban" :label="t('touch.account.catalog')" @click="view = 'catalog'" />
        <NavRow :icon="Download" :label="t('settings.data.exportTitle')" @click="view = 'data'" />
        <NavRow :icon="Wand2" :label="t('setup.run.button')" @click="runSetup" />
        <NavRow :icon="Info" :label="t('settings.about')" :sub="settings.info?.version" @click="view = 'about'" />
      </nav>
    </template>
  </div>
</template>
