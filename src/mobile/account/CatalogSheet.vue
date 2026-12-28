<!-- Create, edit, archive (activities, projects) or delete (tags) one catalog item. -->
<script setup lang="ts">
import { Check } from '@lucide/vue'
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import type { Activity, Project, Tag } from '@/bindings'
import { PALETTE, nextColor } from '@/lib/colors'
import { useActivitiesStore } from '@/stores/activities'
import { projectToInput, useProjectsStore } from '@/stores/projects'
import { useTagsStore } from '@/stores/tags'
import BottomSheet from '../components/BottomSheet.vue'
import ConfirmSheet from '../components/ConfirmSheet.vue'
import { showInvalid } from '../composables/invalidField'
import { run } from '../composables/toast'

export type CatalogKind = 'projects' | 'activities' | 'tags'

const open = defineModel<boolean>('open', { required: true })
const props = defineProps<{ kind: CatalogKind; item: Project | Activity | Tag | null; canDelete?: boolean }>()
const emit = defineEmits<{ created: [id: string] }>()
const { t } = useI18n()
const projects = useProjectsStore()
const activities = useActivitiesStore()
const tags = useTagsStore()

const name = ref('')
const alias = ref('')
const color = ref(PALETTE[0]!)
const projectId = ref('')
const saving = ref(false)
const nameMissing = ref(false)
const nameError = computed(() => nameMissing.value && !name.value.trim())
const confirming = ref(false)
/** Created already, although reloading the list failed: saving again updates it. */
let createdId: string | null = null

const list = computed(() => ({ projects: projects.all, activities: activities.all, tags: tags.all })[props.kind])
const archived = computed(() => {
  const item = props.item
  if (!item) return false
  return 'status' in item ? item.status === 'archived' : 'archived' in item && item.archived
})

watch(
  open,
  (on) => {
    if (!on) return
    const item = props.item
    nameMissing.value = false
    createdId = null
    name.value = item?.name ?? ''
    color.value = item?.color ?? nextColor(list.value.map((x) => x.color))
    alias.value = item && 'alias' in item ? (item.alias ?? '') : ''
    projectId.value = item && 'projectId' in item ? (item.projectId ?? '') : ''
  },
  { immediate: true },
)

async function store(archive: boolean) {
  const base = { name: name.value.trim(), color: color.value }
  const id = props.item?.id ?? createdId
  if (props.kind === 'activities') {
    const input = { ...base, archived: archive }
    if (id) await activities.update(id, input)
    else createdId = (await activities.create(input)).id
    await activities.load()
    if (createdId) emit('created', createdId)
  } else if (props.kind === 'projects') {
    const old = props.item as Project | null
    const status = archive ? ('archived' as const) : old && old.status !== 'archived' ? old.status : ('active' as const)
    const input = {
      ...(old
        ? projectToInput(old)
        : { parentId: null, client: null, budgetMinutes: null, budgetPeriod: 'total' as const, budgetWarnPct: 80, billableDefault: false, costCenterId: null, visibility: 'org' as const, managerId: null, memberIds: [] }),
      ...base,
      alias: alias.value.trim() || null,
      status,
    }
    if (id) await projects.update(id, input)
    else createdId = (await projects.create(input)).id
    await projects.load()
    if (createdId) emit('created', createdId)
  } else {
    const input = { ...base, projectId: projectId.value || null, groupName: (props.item as Tag | null)?.groupName ?? null }
    if (id) await tags.update(id, input)
    else createdId = (await tags.create(input)).id
    await tags.load()
  }
}

async function save(archive = archived.value) {
  nameMissing.value = !name.value.trim()
  if (nameMissing.value) return void showInvalid()
  saving.value = true
  const ok = await run(() => store(archive))
  saving.value = false
  if (ok) open.value = false
}
async function remove() {
  const ok = await run(async () => {
    await tags.remove(props.item!.id)
    await tags.load()
  })
  if (ok) open.value = false
}
</script>

<template>
  <BottomSheet v-model:open="open" :title="t(`${kind}.${item ? 'edit' : 'new'}`)">
    <form class="grid gap-4" novalidate @submit.prevent="save()">
      <label class="block">
        <span class="t-mut mb-1 block text-sm">{{ t(`${kind}.name`) }}</span>
        <input v-model="name" class="t-input" required enterkeyhint="done" :aria-invalid="nameError" :aria-describedby="nameError ? 'catalog-name-error' : undefined" />
        <span v-if="nameError" id="catalog-name-error" class="t-error block" role="alert">{{ t('touch.form.nameRequired') }}</span>
      </label>
      <label v-if="kind === 'projects'" class="block">
        <span class="t-mut mb-1 block text-sm">{{ t('projects.alias') }}</span>
        <input v-model="alias" class="t-input" autocapitalize="characters" autocomplete="off" />
      </label>
      <label v-if="kind === 'tags'" class="block">
        <span class="t-mut mb-1 block text-sm">{{ t('tags.scope') }}</span>
        <select v-model="projectId" class="t-input">
          <option value="">{{ t('tags.global') }}</option>
          <option v-for="p in projects.active" :key="p.id" :value="p.id">{{ p.name }}</option>
        </select>
      </label>
      <fieldset>
        <legend class="t-mut mb-2 text-sm">{{ t(`${kind}.color`) }}</legend>
        <div class="flex flex-wrap gap-2">
          <button
            v-for="c in PALETTE"
            :key="c"
            type="button"
            class="grid size-11 place-items-center rounded-full text-white"
            :style="{ background: c }"
            :aria-pressed="color === c"
            :aria-label="c"
            @click="color = c"
          >
            <Check v-if="color === c" :size="22" :stroke-width="3" />
          </button>
        </div>
      </fieldset>
      <button v-if="item && kind !== 'tags'" type="button" class="t-btn t-btn-plain" :disabled="saving" @click="save(!archived)">
        {{ t(archived ? `${kind}.unarchive` : `${kind}.archive`) }}
      </button>
    </form>
    <template #footer>
      <button v-if="item && kind === 'tags' && canDelete" type="button" class="t-btn t-btn-danger" @click="confirming = true">{{ t('common.delete') }}</button>
      <button type="button" class="t-btn" :disabled="saving" @click="save()">{{ t('common.save') }}</button>
    </template>
  </BottomSheet>
  <ConfirmSheet v-model:open="confirming" :title="t('tags.deleteConfirm', { name: item?.name ?? '' })" :confirm-label="t('common.delete')" danger @confirm="remove" />
</template>
