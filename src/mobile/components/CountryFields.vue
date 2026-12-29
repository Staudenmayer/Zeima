<!-- Country profile and region, with the system's own pickers. -->
<script setup lang="ts">
import { computed } from 'vue'
import { localized, useWorkStore } from '@/stores/work'

const profileId = defineModel<string>('profileId', { required: true })
const region = defineModel<string | null>('region', { required: true })
defineProps<{ disabled?: boolean }>()
const work = useWorkStore()
const profile = computed(() => work.profiles.find((p) => p.id === profileId.value))

function pick(e: Event) {
  profileId.value = (e.target as HTMLSelectElement).value
  region.value = null
}
</script>

<template>
  <div class="grid gap-3">
    <label class="block">
      <span class="t-mut mb-1 block text-sm">{{ $t('work.profile') }}</span>
      <select class="t-input" :value="profileId" :disabled="disabled" @change="pick">
        <option v-for="p in work.profiles" :key="p.id" :value="p.id">{{ localized(p.name) }}</option>
      </select>
    </label>
    <label v-if="profile?.regions.length" class="block">
      <span class="t-mut mb-1 block text-sm">{{ $t('work.region') }}</span>
      <select class="t-input" :value="region ?? ''" :disabled="disabled" @change="region = ($event.target as HTMLSelectElement).value || null">
        <option value="">{{ $t('work.noRegion') }}</option>
        <option v-for="r in profile.regions" :key="r.id" :value="r.id">{{ localized(r.name) }}</option>
      </select>
    </label>
  </div>
</template>
