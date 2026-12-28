<!-- Export of everything as JSON. -->
<script setup lang="ts">
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { toast } from 'vue-sonner'
import { commands } from '@/bindings'
import { call } from '@/lib/ipc'
import { run } from '../composables/toast'

const { t } = useI18n()
const busy = ref(false)

async function exportJson() {
  busy.value = true
  await run(async () => {
    const path = await call(commands.dataExportJson())
    // Android answers with a `content://` address, which says nothing to anybody.
    if (path) toast.success(path.startsWith('content:') ? t('common.saved') : t('reports.exported', { path }))
  })
  busy.value = false
}
</script>

<template>
  <div class="grid gap-3">
    <p class="t-mut">{{ t('settings.data.exportHint') }}</p>
    <button type="button" class="t-btn" :disabled="busy" @click="exportJson">{{ t('settings.data.exportJson') }}</button>
  </div>
</template>
