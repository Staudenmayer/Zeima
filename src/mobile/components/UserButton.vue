<!-- The person's picture or initials; opens the account page. In an organization with the own presence dot. -->
<script setup lang="ts">
import { computed } from 'vue'
import { useRoute } from 'vue-router'
import { PRESENCE_COLORS } from '@/lib/presence'
import { useAccountStore } from '@/stores/account'
import { useOrgStore } from '@/stores/org'
import { useWorkspaceStore } from '@/stores/workspace'
import { sheets } from '../composables/sheets'
import { useIsTablet } from '../composables/useLayout'
import { useTouchNav } from '../composables/useTouchNav'

defineProps<{ size: number }>()
const account = useAccountStore()
const org = useOrgStore()
const workspaces = useWorkspaceStore()
const { goTo } = useTouchNav()
const tablet = useIsTablet()
const route = useRoute()

function show() {
  if (tablet.value) return void (sheets.account = true)
  if (route.path !== '/account') sheets.accountFrom = route.path
  void goTo('/account')
}

const initials = computed(() => {
  const user = account.status.user
  const name = user?.name || user?.email?.split('@')[0] || ''
  return (
    name
      .split(/[\s._-]+/)
      .filter(Boolean)
      .slice(0, 2)
      .map((w) => w[0]!.toUpperCase())
      .join('') || 'L'
  )
})
const dot = computed(() =>
  workspaces.inOrg ? PRESENCE_COLORS[org.presence.find((p) => p.userId === org.myId)?.state ?? 'offline'] : null,
)
</script>

<template>
  <button
    type="button"
    class="relative grid flex-none place-items-center rounded-full font-semibold"
    :class="tablet && 'border'"
    :style="{
      width: `${size}px`,
      height: `${size}px`,
      background: tablet ? 'var(--t-bg)' : 'var(--t-card)',
      borderColor: 'var(--t-bd)',
    }"
    :aria-label="$t('account.title')"
    @click="show"
  >
    <img v-if="org.myAvatar" :src="org.myAvatar" alt="" class="size-full rounded-full object-cover" />
    <span v-else class="text-sm">{{ initials }}</span>
    <span v-if="dot" class="absolute right-0 bottom-0 size-3 rounded-full" :style="{ background: dot, boxShadow: `0 0 0 2px var(${tablet ? '--t-rail' : '--t-bg'})` }" />
  </button>
</template>
