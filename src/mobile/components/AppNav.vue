<!-- Phone: bottom tabs. Tablet: the left rail with logo and account. -->
<script setup lang="ts">
import { useElementSize } from '@vueuse/core'
import { nextTick, onMounted, ref, watch } from 'vue'
import { useRoute } from 'vue-router'
import LogoMark from '@/components/LogoMark.vue'
import { useIsTablet } from '../composables/useLayout'
import { useTouchNav } from '../composables/useTouchNav'
import { labelFit } from '../lib/labelFit'
import UserButton from './UserButton.vue'

const route = useRoute()
const tablet = useIsTablet()
const { items, goTo } = useTouchNav()

// A large system font must not cut labels off. Android zooms every font size, so CSS cannot cap it: measure.
const nav = ref<HTMLElement | null>(null)
const { width } = useElementSize(nav)
async function fit() {
  const el = nav.value
  if (!el) return
  await nextTick()
  el.style.setProperty('--t-label-fit', '1')
  el.style.setProperty('--t-label-fit', String(labelFit([...el.querySelectorAll<HTMLElement>('.t-label')])))
}
watch([items, width, tablet, () => route.path], fit, { flush: 'post' })
onMounted(() => {
  void fit()
  void document.fonts.ready.then(fit)
})
</script>

<template>
  <nav ref="nav" class="t-nav" :class="tablet ? 't-rail' : 't-tabs'" :aria-label="$t('touch.navigation')">
    <LogoMark v-if="tablet" class="t-rail-logo mb-3 size-10 flex-none" />
    <button
      v-for="item in items"
      :key="item.path"
      type="button"
      class="t-tab"
      :aria-label="item.label"
      :aria-current="route.path === item.path ? 'page' : undefined"
      @click="goTo(item.path)"
    >
      <span class="t-pill"><component :is="item.icon" :size="22" /></span>
      <span class="t-label">{{ item.short ?? item.label }}</span>
    </button>
    <UserButton v-if="tablet" :size="48" class="mt-auto" />
  </nav>
</template>

<style scoped>
.t-nav {
  display: flex;
  flex: none;
}
.t-tabs {
  min-height: calc(72px + var(--safe-b));
  padding: 0 var(--safe-r) var(--safe-b) var(--safe-l);
  border-top: 1px solid var(--t-bd);
}
.t-rail {
  flex-direction: column;
  align-items: center;
  gap: 4px;
  width: calc(96px + var(--safe-l));
  overflow-y: auto;
  /* The account button keeps the same 24px to the side and the bottom. The gesture handle
     (inset up to 32px) sits mid-screen, not here; taller button bars are cleared fully. */
  --rail-b: max(0px, min(var(--safe-b), (var(--safe-b) - 32px) * 99));
  padding: calc(16px + var(--safe-t)) 0 calc(24px + var(--rail-b)) var(--safe-l);
  border-right: 1px solid var(--t-bd);
  background: var(--t-rail);
}
.t-tab {
  display: flex;
  flex: 1 1 0;
  min-width: 0;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 2px;
  font-size: 12px;
  line-height: 16px;
  color: var(--t-mut);
}
.t-rail .t-tab {
  flex: none;
  width: 80px;
  min-height: 72px;
}
.t-label {
  max-width: 100%;
  font-size: calc(12px * var(--t-label-fit, 1));
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.t-pill {
  display: grid;
  place-items: center;
  width: 56px;
  height: 32px;
  border-radius: 999px;
}
.t-tab[aria-current='page'] {
  color: var(--t-pri);
  font-weight: 600;
}
.t-tab[aria-current='page'] .t-pill {
  background: var(--t-tint);
}
/* A phone on its side: all destinations fit without scrolling. */
@media (max-height: 500px) {
  .t-rail {
    gap: 0;
    padding-top: calc(4px + var(--safe-t));
    padding-bottom: calc(4px + var(--safe-b));
  }
  .t-rail-logo {
    display: none;
  }
  .t-rail .t-tab {
    min-height: 50px;
  }
  .t-rail .t-pill {
    height: 28px;
  }
}
</style>
