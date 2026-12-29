<!-- Version and licences. -->
<script setup lang="ts">
import { useI18n } from 'vue-i18n'
import { useSettingsStore } from '@/stores/settings'
import pkg from '../../../package.json'
import licence from '../../../LICENSE?raw'

const { t } = useI18n()
const settings = useSettingsStore()
/** The file is wrapped at a fixed width: keep only the paragraphs. */
const paragraphs = licence.trim().split(/\n\s*\n/)
const libraries = Object.keys(pkg.dependencies).filter((n) => !n.startsWith('@zeima/'))
</script>

<template>
  <div class="grid gap-4">
    <dl class="t-card flex justify-between gap-3">
      <dt class="t-mut">{{ t('settings.version') }}</dt>
      <dd class="t-mono">{{ settings.info?.version }}</dd>
    </dl>
    <section>
      <h3 class="t-h2 mb-2">{{ t('touch.account.licence') }}</h3>
      <p v-for="p in paragraphs" :key="p" class="t-mut mb-2 text-[13px] leading-5 break-words">{{ p }}</p>
    </section>
    <section>
      <h3 class="t-h2 mb-2">{{ t('touch.account.libraries') }}</h3>
      <ul class="t-mut text-[13px] leading-6">
        <li v-for="name in libraries" :key="name" class="break-all">{{ name }}</li>
      </ul>
    </section>
  </div>
</template>
