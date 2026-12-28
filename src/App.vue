<script setup lang="ts">
import { computed, defineAsyncComponent } from 'vue'
import { useRoute } from 'vue-router'
import { useColorMode } from '@vueuse/core'
import 'vue-sonner/style.css'
import { Toaster } from '@/components/ui/sonner'
import AuthLayout from './layouts/auth.vue'
import BareLayout from './layouts/bare.vue'
import DefaultLayout from './layouts/default.vue'
import PrintLayout from './layouts/print.vue'
import { openSheets } from './mobile/composables/openSheets'
import { isTouchUi } from './mobile/platform'

// Loaded only where the touch UI runs.
const TouchLayout = defineAsyncComponent(() => import('./mobile/TouchLayout.vue'))
// Toasts sit above the tabs and the floating buttons there; over a sheet they go to the top,
// so they do not cover its fields or its Save button.
const bottom = { bottom: 'calc(var(--android-safe-bottom, env(safe-area-inset-bottom, 0px)) + 148px)' }
const top = { top: 'calc(var(--android-safe-top, env(safe-area-inset-top, 0px)) + 4px)' }
const toaster = computed(() => {
  if (!isTouchUi) return { position: 'bottom-right' as const }
  return openSheets.value
    ? { position: 'top-center' as const, offset: top, mobileOffset: top }
    : { position: 'bottom-center' as const, offset: bottom, mobileOffset: bottom }
})

// Applies the stored theme (light/dark/system) in every window, including
// the quick-switch and prompt windows that have no theme switch.
useColorMode()

const route = useRoute()

const layout = computed(() => {
  // Also before the first navigation has set the route's meta.
  if (isTouchUi) return TouchLayout
  switch (route.meta.layout) {
    case 'auth':
      return AuthLayout
    case 'bare':
      return BareLayout
    case 'print':
      return PrintLayout
    default:
      return DefaultLayout
  }
})
</script>

<template>
  <component :is="layout">
    <RouterView />
  </component>
  <Toaster rich-colors v-bind="toaster" />
</template>
