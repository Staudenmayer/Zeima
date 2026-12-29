<!-- The chips of activities or projects, with one more that creates a new one and picks it. -->
<script setup lang="ts">
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import CatalogSheet from '../account/CatalogSheet.vue'
import ChipGroup, { type Chip } from './ChipGroup.vue'

// The attributes (aria-invalid) belong to the chips, not to the sheet beside them.
defineOptions({ inheritAttrs: false })
const model = defineModel<string | null>({ required: true })
defineProps<{ kind: 'activities' | 'projects'; options: Chip<string>[]; label: string; clearable?: boolean }>()
const { t } = useI18n()
const creating = ref(false)
</script>

<template>
  <ChipGroup v-bind="$attrs" v-model="model" :options="options" :label="label" :clearable="clearable" :add-label="t(`${kind}.new`)" @add="creating = true" />
  <CatalogSheet v-model:open="creating" :kind="kind" :item="null" @created="model = $event" />
</template>
