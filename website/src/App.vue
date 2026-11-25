<script setup lang="ts">
import SiteHeader from './components/SiteHeader.vue'
import SiteFooter from './components/SiteFooter.vue'

function skipToContent() {
  document.getElementById('main')?.focus()
}
</script>

<template>
  <v-app>
    <a href="#main" class="skip" @click.prevent="skipToContent">Skip to content</a>
    <SiteHeader />
    <v-main id="main" tabindex="-1" style="outline:none">
      <router-view />
      <SiteFooter />
    </v-main>
  </v-app>
</template>

<style>
.skip { position: absolute; left: 8px; top: -60px; z-index: 2000; background: var(--fg); color: var(--bg); padding: 10px 16px; border-radius: 8px; text-decoration: none; }
.skip:focus { top: 8px; }
</style>
