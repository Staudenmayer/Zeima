<script setup lang="ts">
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { toast } from 'vue-sonner'
import { commands, type AddonInfo, type AddonOrgAccess } from '@/bindings'
import { Button } from '@/components/ui/button'
import { AppError, call, callOrToast, errorMessage } from '@/lib/ipc'

// Which organizations' time entries the add-on may receive. Allowing asks in a window of the app's own.
const props = defineProps<{ addon: AddonInfo }>()
const emit = defineEmits<{ changed: [addon: AddonInfo] }>()

const { t } = useI18n()
const list = ref<AddonOrgAccess[]>([])
const busy = ref(false)

async function load() {
  list.value = (await callOrToast(commands.addonOrgAccess(props.addon.record.id))) ?? []
}
// Saved settings (another address) change what is allowed.
watch(() => props.addon, load, { immediate: true })

async function run(action: () => Promise<AddonInfo>) {
  busy.value = true
  try {
    emit('changed', await action())
  } catch (err) {
    // Declined in the app's own question: nothing to report.
    if (err instanceof AppError && err.code === 'cancelled') return
    if (err instanceof AppError && err.code === 'addon_address_missing') toast.error(t('addons.secret.addressMissing'))
    else toast.error(errorMessage(err))
  } finally {
    busy.value = false
  }
}

const allow = (org: AddonOrgAccess) => run(() => call(commands.addonOrgAllow(props.addon.record.id, org.workspaceId)))
const revoke = (org: AddonOrgAccess) => run(() => call(commands.addonOrgRevoke(props.addon.record.id, org.workspaceId)))
</script>

<template>
  <section v-if="list.length" class="grid gap-2 border-t pt-3">
    <h3 class="text-sm font-medium">{{ $t('addons.orgAccess.title') }}</h3>
    <p class="text-xs text-muted-foreground">{{ $t('addons.orgAccess.hint') }}</p>
    <div v-for="org in list" :key="org.workspaceId" class="flex flex-wrap items-center gap-2 text-sm">
      <div class="min-w-0 flex-1">
        <div class="truncate">{{ org.name }}</div>
        <div v-if="org.blocked" class="text-xs break-words text-destructive">{{ org.blocked }}</div>
        <div v-else class="text-xs break-all text-muted-foreground">
          {{ org.allowedFor ? $t('addons.orgAccess.allowedFor', { host: org.allowedFor }) : $t('addons.orgAccess.notAllowed') }}
        </div>
      </div>
      <Button v-if="org.allowedFor" type="button" size="sm" variant="outline" :disabled="busy" @click="revoke(org)">{{ $t('addons.orgAccess.revoke') }}</Button>
      <Button v-else type="button" size="sm" variant="outline" :disabled="busy || !!org.blocked" @click="allow(org)">{{ $t('addons.orgAccess.allow') }}</Button>
    </div>
  </section>
</template>
