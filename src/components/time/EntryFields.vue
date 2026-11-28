<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { commands, type AddonEntryField, type AddonFieldOption } from '@/bindings'
import { entryFieldKey, withField, type EntryFields } from '@/lib/entryFields'
import { call } from '@/lib/ipc'
import EntryFieldChips from './EntryFieldChips.vue'
import EntryFieldInput from './EntryFieldInput.vue'

// The add-on fields of the entry form: a search box per field of the enabled add-ons, and chips for values whose
// add-on is not there (any more), which can only be removed.
defineProps<{ projectId: string | null }>()
const fields = defineModel<EntryFields>({ required: true })
const emit = defineEmits<{ pick: [option: AddonFieldOption] }>()

const available = ref<AddonEntryField[]>([])
onMounted(async () => {
  available.value = await call(commands.addonEntryFields()).catch(() => [])
})

const keys = computed(() => new Set(available.value.map((f) => entryFieldKey(f.addonId, f.key))))
const others = computed<EntryFields>(() => Object.fromEntries(Object.entries(fields.value).filter(([key]) => !keys.value.has(key))))
const keyOf = (f: AddonEntryField) => entryFieldKey(f.addonId, f.key)
</script>

<template>
  <div v-if="available.length" class="grid grid-cols-2 items-start gap-3 phone:grid-cols-1">
    <EntryFieldInput
      v-for="f in available"
      :key="keyOf(f)"
      :field="f"
      :project-id="projectId"
      :model-value="fields[keyOf(f)] ?? null"
      @update:model-value="fields = withField(fields, keyOf(f), $event)"
      @pick="emit('pick', $event)"
    />
  </div>
  <div v-if="Object.keys(others).length">
    <EntryFieldChips :fields="others" removable @remove="fields = withField(fields, $event, null)" />
  </div>
</template>
