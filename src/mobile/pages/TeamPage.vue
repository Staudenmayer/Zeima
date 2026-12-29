<!-- Who is where right now, in an organization's workspace. -->
<script setup lang="ts">
import { computed, onBeforeUnmount, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { events } from '@/bindings'
import { PRESENCE_COLORS } from '@/lib/presence'
import { useOrgStore } from '@/stores/org'
import { useProjectsStore } from '@/stores/projects'
import { useWorkspaceStore } from '@/stores/workspace'
import EmptyState from '../components/EmptyState.vue'
import LoadState from '../components/LoadState.vue'
import { useLoad } from '../composables/useLoad'
import { teamRows } from '../lib/team'

const { t } = useI18n()
const org = useOrgStore()
const projects = useProjectsStore()
const workspaces = useWorkspaceStore()

const { loading, error, load } = useLoad(async () => {
  const id = workspaces.active?.orgId
  if (id) await org.loadGlance(id)
})
watch(() => workspaces.active?.orgId, load, { immediate: true })

const reload = () => void org.loadPresence().catch(() => {})
const unlisten = events.presenceChanged.listen((e) => {
  if (e.payload.orgId === org.activeId) reload()
})
const timer = setInterval(reload, 60_000)
onBeforeUnmount(() => {
  clearInterval(timer)
  void unlisten.then((fn) => fn())
})

const rows = computed(() =>
  teamRows(org.people, org.presence).map((p) => {
    const name = p.name || t('team.someone')
    const state = p.state === 'offline' ? t('org.offline') : t(`org.presenceStates.${p.state}`)
    const project = p.projectId ? projects.byId.get(p.projectId)?.name : undefined
    return {
      ...p,
      name,
      initials: name.split(/\s+/).slice(0, 2).map((w) => w[0]?.toUpperCase()).join(''),
      dot: PRESENCE_COLORS[p.state],
      what: project ? `${state} · ${t('directory.workingOn', { project })}` : state,
    }
  }),
)
</script>

<template>
  <section class="mx-auto max-w-3xl">
    <h2 class="t-h2 mb-2">{{ t('touch.team.now') }}</h2>
    <LoadState :loading="loading" :error="error" @retry="load">
      <ul v-if="rows.length" class="t-team">
        <li v-for="p in rows" :key="p.id" class="t-person">
          <span class="relative grid size-10 flex-none place-items-center rounded-full text-[13px] font-semibold" style="background: var(--t-card)">
            <img v-if="org.avatarOf(p.id)" :src="org.avatarOf(p.id)!" alt="" class="size-full rounded-full object-cover" />
            <template v-else>{{ p.initials }}</template>
            <span class="absolute -right-px -bottom-px size-3 rounded-full" :style="{ background: p.dot, border: '2px solid var(--t-bg)' }" />
          </span>
          <span class="min-w-0 flex-1">
            <span class="block truncate font-medium">{{ p.name }}</span>
            <span class="t-mut block text-[13px] break-words">{{ p.what }}</span>
          </span>
        </li>
      </ul>
      <EmptyState v-else :text="t('directory.empty')" />
    </LoadState>
  </section>
</template>

<style scoped>
.t-team {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  gap: 6px;
}
.t-person {
  display: flex;
  align-items: center;
  gap: 12px;
  min-height: 56px;
}
@media (min-width: 600px) {
  .t-team {
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 12px;
  }
  .t-person {
    padding: 14px;
    border: 1px solid var(--t-bd);
    border-radius: 20px;
  }
}
</style>
