<!-- The tags of an entry or meeting: toggle the usable ones, or type a new one (as the desktop's tag field). -->
<script setup lang="ts">
import { Plus } from '@lucide/vue'
import { computed, ref } from 'vue'
import { nextColor } from '@/lib/colors'
import { useTagsStore } from '@/stores/tags'
import { useWorkspaceStore } from '@/stores/workspace'
import { run } from '../composables/toast'

const props = defineProps<{ projectId: string | null }>()
const selected = defineModel<string[]>({ required: true })
const tags = useTagsStore()
const workspaces = useWorkspaceStore()

// Those already chosen stay, so they can be taken off.
const shown = computed(() => {
  const usable = tags.usableFor(props.projectId)
  return [...usable, ...tags.all.filter((t) => selected.value.includes(t.id) && !usable.includes(t))]
})
const query = ref('')
const typed = computed(() => query.value.trim())
const matches = computed(() => shown.value.filter((t) => t.name.toLowerCase().includes(typed.value.toLowerCase()) || selected.value.includes(t.id)))
const canCreate = computed(() => workspaces.can('tag.write'))
const isNew = computed(() => typed.value !== '' && !shown.value.some((t) => t.name.toLowerCase() === typed.value.toLowerCase()))

const toggle = (id: string) => (selected.value = selected.value.includes(id) ? selected.value.filter((x) => x !== id) : [...selected.value, id])

async function create() {
  const existing = shown.value.find((t) => t.name.toLowerCase() === typed.value.toLowerCase())
  if (existing) {
    if (!selected.value.includes(existing.id)) toggle(existing.id)
    query.value = ''
    return
  }
  if (!typed.value || !canCreate.value) return
  await run(async () => {
    const tag = await tags.create({ name: typed.value, color: nextColor(tags.all.map((t) => t.color)), projectId: null, groupName: null })
    // Picked before reloading: should that fail, trying again must not create a second one.
    selected.value = [...selected.value, tag.id]
    query.value = ''
    await tags.load()
  })
}
</script>

<template>
  <div v-if="shown.length || canCreate">
    <div class="t-mut mb-2 text-sm">{{ $t('entry.tags') }} {{ $t('common.optional') }}</div>
    <div v-if="matches.length" class="mb-2 flex flex-wrap gap-2" role="group" :aria-label="$t('entry.tags')">
      <button v-for="tag in matches" :key="tag.id" type="button" class="t-tag" :aria-pressed="selected.includes(tag.id)" @click="toggle(tag.id)">
        <span class="t-dot" :style="{ background: tag.color }" />
        <span class="truncate">{{ tag.name }}</span>
      </button>
    </div>
    <div v-if="canCreate || shown.length > 8" class="flex gap-2">
      <input v-model="query" class="t-input !min-h-11" autocomplete="off" enterkeyhint="done" :placeholder="$t(canCreate ? 'entry.searchTags' : 'table.search')" :aria-label="$t('entry.tags')" @keydown.enter.prevent="create" />
      <button v-if="canCreate && isNew" type="button" class="t-tag flex-none" @click="create"><Plus :size="16" />{{ $t('touch.timesheet.createTag') }}</button>
    </div>
  </div>
</template>

<style scoped>
.t-tag {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  max-width: 100%;
  min-height: 44px;
  padding: 0 16px;
  border: 1px solid var(--t-bd);
  border-radius: 999px;
  font-size: 14px;
}
.t-tag[aria-pressed='true'] {
  border-color: var(--t-pri);
  background: var(--t-tint);
  font-weight: 600;
  box-shadow: inset 0 0 0 1px var(--t-pri);
}
</style>
