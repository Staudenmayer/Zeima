<template>
  <SidebarProvider class="h-svh overflow-hidden">
    <AppSidebar />
    <SidebarInset class="min-h-0 min-w-0">
      <header class="flex h-14 min-w-0 shrink-0 items-center gap-1.5 border-b px-2 roomy:gap-2 roomy:px-4">
        <SidebarTrigger class="-ml-1" />
        <Separator orientation="vertical" class="mr-2 data-[orientation=vertical]:h-4" />
        <span class="truncate text-xl font-medium roomy:text-base">{{ route.meta.titleKey ? $t(route.meta.titleKey) : '' }}</span>
        <div class="ml-auto flex min-w-0 items-center gap-1.5 roomy:gap-2">
          <TimerPill />
        </div>
      </header>
      <main
        ref="scroller"
        :class="['min-h-0 min-w-0 flex-1 overflow-y-auto p-3 roomy:p-4 min-[800px]:p-6', route.meta.fill ? 'flex flex-col' : '']"
      >
        <SectionTabs />
        <slot />
      </main>
      <SetupWizard />
    </SidebarInset>
    <OnlineSidebar v-if="workspaces.inOrg" class="hidden lg:block" />
  </SidebarProvider>
</template>

<script setup lang="ts">
import { onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRoute } from 'vue-router'
import { toast } from 'vue-sonner'
import AppSidebar from '@/components/AppSidebar.vue'
import OnlineSidebar from '@/components/time/OnlineSidebar.vue'
import SectionTabs from '@/components/SectionTabs.vue'
import SetupWizard from '@/components/time/SetupWizard.vue'
import TimerPill from '@/components/time/TimerPill.vue'
import { Separator } from '@/components/ui/separator'
import { SidebarInset, SidebarProvider, SidebarTrigger } from '@/components/ui/sidebar'
import { useUpdatesStore } from '@/stores/updates'
import { useWorkspaceStore } from '@/stores/workspace'

const route = useRoute()
const scroller = ref<HTMLElement | null>(null)
// The main pane scrolls (not the window); a new page starts at its top.
watch(() => route.path, () => scroller.value?.scrollTo({ top: 0 }))
const { t } = useI18n()
const updates = useUpdatesStore()
const workspaces = useWorkspaceStore()

// A quiet look for a newer version shortly after the app starts. Offline, or
// in a development build, it finds nothing and says nothing.
onMounted(() => {
  setTimeout(async () => {
    try {
      const found = await updates.check()
      if (found) {
        toast(t('settings.updateAvailable', { version: found.version }), {
          duration: 15_000,
          action: { label: t('settings.updateInstallShort'), onClick: () => void updates.install() },
        })
      }
    } catch {
      // not worth a message
    }
  }, 15_000)
})
</script>
