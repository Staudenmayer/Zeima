<!-- A floating button of a page. The layout places it above the timer bar and the tabs. -->
<script setup lang="ts">
import type { LucideIcon } from '@lucide/vue'

// The button is teleported, so the page's listeners are bound to it by hand.
defineOptions({ inheritAttrs: false })
defineProps<{ icon: LucideIcon; label: string }>()
</script>

<template>
  <Teleport defer to="#t-fabs">
    <button v-bind="$attrs" type="button" class="t-fab" :aria-label="label" :title="label">
      <component :is="icon" :size="26" />
    </button>
  </Teleport>
</template>
