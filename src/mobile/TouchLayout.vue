<!-- The shell of the touch UI: header, page, floating buttons, running timer and navigation. -->
<script setup lang="ts">
import { Play } from '@lucide/vue'
import { useElementSize } from '@vueuse/core'
import { computed, onMounted, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import { useAccountStore } from '@/stores/account'
import { useWorkspaceStore } from '@/stores/workspace'
import AppHeader from './components/AppHeader.vue'
import AppNav from './components/AppNav.vue'
import RunningBar from './components/RunningBar.vue'
import { openStart, sheets } from './composables/sheets'
import { setupShowing } from './composables/openSheets'
import { askForNotifications } from './composables/notificationPermission'
import { useKeyboardInset } from './composables/useKeyboardInset'
import { useOpenTimer } from './composables/useOpenTimer'
import { useIsTablet } from './composables/useLayout'
import { useSignIn } from './composables/useSignIn'
import { useTimerActions } from './composables/useTimerActions'
import { useTouchNav } from './composables/useTouchNav'
import EntrySheet from './sheets/EntrySheet.vue'
import MeetingSheet from './sheets/MeetingSheet.vue'
import { pendingConflict } from '@/composables/useTaskConflict'
import FirstRun from './FirstRun.vue'
import AccountSheet from './sheets/AccountSheet.vue'
import StartTimerSheet from './sheets/StartTimerSheet.vue'
import TaskConflictSheet from './sheets/TaskConflictSheet.vue'
import TemplateSheet from './sheets/TemplateSheet.vue'
import WorkspaceSheet from './sheets/WorkspaceSheet.vue'
import './theme.css'

const route = useRoute()
const tablet = useIsTablet()
const account = useAccountStore()
const workspaces = useWorkspaceStore()
const { active } = useTimerActions()
const { goTo } = useTouchNav()
useKeyboardInset()
// Listens from the start: a sign-in can finish on any page.
useSignIn()
useOpenTimer(goTo)

const sheetOpen = computed(() => Boolean(sheets.start || sheets.entry || sheets.meeting || sheets.template || sheets.workspace || sheets.account || pendingConflict.value))
const scroller = ref<HTMLElement | null>(null)
// The floating buttons and, on tablet, the running bar: the page scrolls clear of them.
const floating = ref<HTMLElement | null>(null)
const { height: floatingHeight } = useElementSize(floating)
watch(() => route.path, () => scroller.value?.scrollTo({ top: 0 }))
// Not immediate, and the timer is loaded before the app mounts: only a start by the person asks.
watch(active, (on) => on && void askForNotifications())

// What the desktop sidebar does: account, sync state and workspaces.
onMounted(async () => {
  await account.load()
  await account.loadSync()
  await workspaces.load().catch(() => {})
})
watch(() => account.sync?.lastSyncedAt, () => void workspaces.load().catch(() => {}))
watch(() => account.status.signedIn, (on) => !on && void workspaces.load().catch(() => {}))
// The team page belongs to organizations.
watch(
  () => [route.path, workspaces.active?.kind],
  ([path, kind]) => {
    if (path === '/team' && kind === 'personal') void goTo('/')
  },
)
</script>

<template>
  <div class="touch-ui t-shell" :class="{ 't-shell-tablet': tablet }">
    <AppNav v-if="tablet" :inert="setupShowing || undefined" />
    <div class="t-column" :inert="setupShowing || undefined">
      <AppHeader />
      <div class="relative min-h-0 flex-1">
        <main ref="scroller" class="t-main" :style="{ '--t-float': `${floatingHeight}px` }">
          <slot />
        </main>
        <div ref="floating" class="t-floating">
          <div id="t-fabs" class="t-fabs">
            <button
              v-if="!active && (tablet || route.path === '/')"
              type="button"
              class="t-fab t-fab-start"
              :aria-label="$t('touch.startTimer')"
              :title="$t('touch.startTimer')"
              @click="openStart()"
            >
              <Play :size="26" fill="currentColor" />
            </button>
          </div>
          <RunningBar v-if="tablet && active && !sheetOpen" class="t-running-slot" />
        </div>
      </div>
      <template v-if="!tablet">
        <RunningBar v-if="active && !sheetOpen" class="mx-3 mb-2" />
        <AppNav />
      </template>
    </div>

    <StartTimerSheet />
    <EntrySheet />
    <MeetingSheet />
    <TemplateSheet />
    <WorkspaceSheet />
    <AccountSheet />
    <TaskConflictSheet />
    <FirstRun />
  </div>
</template>

<style>
.t-shell {
  display: flex;
  height: 100dvh;
  overflow: hidden;
  background: var(--t-bg);
}
.t-column {
  display: flex;
  flex: 1;
  min-width: 0;
  flex-direction: column;
}
.t-main {
  height: 100%;
  overflow-y: auto;
  overscroll-behavior: contain;
  /* Room under the last item: the floating column, its offset and a gap. */
  padding: 8px calc(16px + var(--safe-r)) calc(var(--t-float, 0px) + 28px) calc(16px + var(--safe-l));
}
.t-shell-tablet .t-main {
  padding: 24px calc(24px + var(--safe-r)) calc(var(--t-float, 0px) + var(--safe-b) + 40px) 24px;
}
.t-floating {
  position: absolute;
  right: calc(16px + var(--safe-r));
  bottom: 12px;
  left: calc(16px + var(--safe-l));
  display: flex;
  flex-direction: column;
  align-items: flex-end;
  gap: 12px;
  pointer-events: none;
}
.t-floating * {
  pointer-events: auto;
}
.t-shell-tablet .t-floating {
  right: calc(24px + var(--safe-r));
  bottom: calc(24px + var(--safe-b));
  left: 24px;
}
.t-fabs {
  display: flex;
  flex-direction: column;
  align-items: flex-end;
  gap: 12px;
}
/* The start button sits below the page's own buttons. */
.t-fab-start {
  order: 1;
}
.t-fab {
  display: grid;
  place-items: center;
  width: 60px;
  height: 60px;
  border-radius: 16px;
  background: var(--t-pri);
  color: var(--t-onpri);
  box-shadow: var(--t-shadow);
}
.t-shell-tablet .t-fab {
  width: 64px;
  height: 64px;
  border-radius: 18px;
}
.t-running-slot {
  align-self: stretch;
  min-height: 68px;
}
</style>
