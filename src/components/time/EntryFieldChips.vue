<script setup lang="ts">
import { computed } from 'vue'
import { X } from '@lucide/vue'
import { fieldList, type EntryFields } from '@/lib/entryFields'

// The add-on fields of an entry as chips: the value, with the label as tooltip. Plain text only.
const props = defineProps<{ fields: EntryFields | null | undefined; removable?: boolean }>()
const emit = defineEmits<{ remove: [key: string] }>()
const list = computed(() => fieldList(props.fields))
</script>

<template>
  <span v-if="list.length" class="inline-flex max-w-full flex-wrap items-center gap-1 align-middle">
    <span
      v-for="f in list"
      :key="f.key"
      class="inline-flex max-w-48 items-center gap-1 rounded-md border bg-muted/50 px-1.5 py-0.5 text-xs text-foreground"
      :title="f.value.label || f.value.value"
    >
      <span class="truncate">{{ f.value.value }}</span>
      <button
        v-if="removable"
        type="button"
        class="rounded text-muted-foreground hover:text-foreground"
        :aria-label="$t('entryFields.remove', { value: f.value.value })"
        @click="emit('remove', f.key)"
      >
        <X class="size-3" />
      </button>
    </span>
  </span>
</template>
