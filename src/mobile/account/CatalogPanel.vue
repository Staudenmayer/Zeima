<!-- Projects, activities and tags: list, add, edit, archive. -->
<script setup lang="ts">
import { Plus } from '@lucide/vue'
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import type { Activity, Project, Tag } from '@/bindings'
import { useActivitiesStore } from '@/stores/activities'
import { useProjectsStore } from '@/stores/projects'
import { useTagsStore } from '@/stores/tags'
import { useWorkspaceStore } from '@/stores/workspace'
import EmptyState from '../components/EmptyState.vue'
import LoadState from '../components/LoadState.vue'
import SegmentedControl from '../components/SegmentedControl.vue'
import { useLoad } from '../composables/useLoad'
import CatalogSheet, { type CatalogKind } from './CatalogSheet.vue'

const { t } = useI18n()
const activities = useActivitiesStore()
const projects = useProjectsStore()
const tags = useTagsStore()
const workspaces = useWorkspaceStore()

const kind = ref<CatalogKind>('projects')
const open = ref(false)
const editing = ref<Project | Activity | Tag | null>(null)
const { loading, error, load } = useLoad(() => Promise.all([projects.load(), activities.load(), tags.load()]))
void load()

const rows = computed(() => {
  if (kind.value === 'projects') return projects.all.map((p) => ({ item: p, sub: p.alias ?? '', archived: p.status === 'archived' }))
  if (kind.value === 'activities') return activities.all.map((a) => ({ item: a, sub: '', archived: a.archived }))
  return tags.all.map((x) => ({ item: x, sub: x.projectId ? (projects.byId.get(x.projectId)?.name ?? '') : t('tags.global'), archived: false }))
})
const sorted = computed(() => [...rows.value].sort((a, b) => Number(a.archived) - Number(b.archived) || a.item.name.localeCompare(b.item.name)))

// In an organization the role decides (the server enforces it).
const canEdit = computed(() => kind.value === 'activities' || workspaces.can(kind.value === 'projects' ? 'project.write' : 'tag.write'))

function show(item: Project | Activity | Tag | null) {
  editing.value = item
  open.value = true
}
</script>

<template>
  <div class="grid gap-3">
    <SegmentedControl
      v-model="kind"
      :label="t('touch.account.catalog')"
      :options="[{ value: 'projects', label: t('nav.projects') }, { value: 'activities', label: t('nav.activities') }, { value: 'tags', label: t('nav.tags') }]"
    />
    <LoadState :loading="loading" :error="error" @retry="load">
      <div class="grid gap-3">
        <button v-if="canEdit" type="button" class="t-btn t-btn-plain !min-h-12" @click="show(null)"><Plus :size="20" /> {{ t(`${kind}.new`) }}</button>
        <p v-else class="t-mut text-sm">{{ t('touch.account.readOnlyCatalog') }}</p>
        <ul v-if="sorted.length">
          <li v-for="r in sorted" :key="r.item.id" class="border-b last:border-b-0" style="border-color: var(--t-bd)">
            <button type="button" class="flex min-h-14 w-full items-center gap-3 py-2 text-left" :disabled="!canEdit" @click="show(r.item)">
              <span class="t-dot" :style="{ background: r.item.color }" />
              <span class="min-w-0 flex-1" :class="{ 'opacity-60': r.archived }">
                <span class="block truncate font-medium">{{ r.item.name }}</span>
                <span v-if="r.sub" class="t-mut block truncate text-[13px]">{{ r.sub }}</span>
              </span>
              <span v-if="r.archived" class="t-mut text-xs">{{ t('activities.archived') }}</span>
            </button>
          </li>
        </ul>
        <EmptyState v-else :text="t(`touch.account.empty.${kind}`)" />
      </div>
    </LoadState>
    <CatalogSheet v-model:open="open" :kind="kind" :item="editing" :can-delete="workspaces.can('tag.delete')" />
  </div>
</template>
