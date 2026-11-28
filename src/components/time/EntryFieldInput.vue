<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { X } from '@lucide/vue'
import { commands, type AddonEntryField, type AddonFieldOption, type EntryFieldValue } from '@/bindings'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { debouncedSearch, type SearchState } from '@/lib/entryFields'
import { call } from '@/lib/ipc'

// Searchable choice for one add-on field. What the add-on answers is shown as text only.
const props = defineProps<{ field: AddonEntryField; projectId: string | null }>()
const value = defineModel<EntryFieldValue | null>({ required: true })
const emit = defineEmits<{ pick: [option: AddonFieldOption] }>()

const id = computed(() => `entry-field-${props.field.addonId}-${props.field.key}`)
const query = ref('')
const open = ref(false)
const selected = ref(0)
const state = ref<SearchState<AddonFieldOption>>({ results: [], error: null, busy: false })

const search = debouncedSearch<AddonFieldOption>(
  (q) => call(commands.addonFieldSearch(props.field.addonId, props.field.key, q, props.projectId)),
  (next) => {
    state.value = next
    selected.value = 0
  },
)
onBeforeUnmount(search.cancel)

function close() {
  search.cancel()
  open.value = false
}

watch(query, (q) => {
  if (!q.trim()) return close()
  open.value = true
  search.run(q.trim())
})

function choose(option: AddonFieldOption | undefined) {
  if (!option) return
  value.value = { value: option.value, label: option.label, ref: null }
  emit('pick', option)
  query.value = ''
  close()
}

function onKeydown(e: KeyboardEvent) {
  const count = state.value.results.length
  if (e.key === 'Enter') {
    // Never submits the form around it.
    e.preventDefault()
    if (open.value) choose(state.value.results[selected.value])
  } else if (!open.value) {
    return
  } else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
    e.preventDefault()
    const step = e.key === 'ArrowDown' ? 1 : -1
    selected.value = count ? (selected.value + step + count) % count : 0
  } else if (e.key === 'Escape') {
    e.preventDefault()
    e.stopPropagation()
    query.value = ''
  }
}
</script>

<template>
  <div class="grid min-w-0 gap-2">
    <Label :for="id">{{ field.label }} <span class="font-normal text-muted-foreground">{{ field.addonName }}</span></Label>
    <div v-if="value" class="flex h-9 min-w-0 items-center gap-2 rounded-md border px-3 text-sm" :title="value.label">
      <span class="shrink-0 font-medium">{{ value.value }}</span>
      <span class="min-w-0 flex-1 truncate text-muted-foreground">{{ value.label }}</span>
      <button type="button" class="shrink-0 rounded text-muted-foreground hover:text-foreground" :aria-label="$t('entryFields.clear', { field: field.label })" @click="value = null">
        <X class="size-4" />
      </button>
    </div>
    <div v-else class="relative">
      <Input
        :id="id"
        v-model="query"
        :placeholder="field.placeholder ?? $t('entryFields.search')"
        autocomplete="off"
        spellcheck="false"
        role="combobox"
        aria-autocomplete="list"
        :aria-expanded="open"
        :aria-controls="`${id}-list`"
        @keydown="onKeydown"
        @blur="query = ''"
      />
      <div v-if="open" :id="`${id}-list`" role="listbox" class="absolute inset-x-0 top-full z-50 mt-1 max-h-60 overflow-y-auto rounded-md border bg-popover p-1 text-sm text-popover-foreground shadow-md">
        <p v-if="state.error" class="px-2 py-1.5 break-words text-destructive">{{ state.error }}</p>
        <p v-else-if="state.busy" class="px-2 py-1.5 text-muted-foreground">{{ $t('entryFields.searching') }}</p>
        <p v-else-if="state.results.length === 0" class="px-2 py-1.5 text-muted-foreground">{{ $t('entryFields.noResults') }}</p>
        <div
          v-for="(option, i) in state.results"
          :key="`${option.value}/${i}`"
          role="option"
          :aria-selected="i === selected"
          class="cursor-pointer rounded-sm px-2 py-1.5"
          :class="i === selected ? 'bg-accent text-accent-foreground' : ''"
          @mousemove="selected = i"
          @mousedown.prevent="choose(option)"
        >
          <div class="flex min-w-0 gap-2">
            <span class="shrink-0 font-medium">{{ option.value }}</span>
            <span class="min-w-0 truncate">{{ option.label }}</span>
          </div>
          <div v-if="option.detail" class="truncate text-xs text-muted-foreground">{{ option.detail }}</div>
        </div>
      </div>
    </div>
  </div>
</template>
