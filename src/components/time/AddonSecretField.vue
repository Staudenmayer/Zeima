<script setup lang="ts">
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { toast } from 'vue-sonner'
import { commands, type AddonInfo, type SettingField } from '@/bindings'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { AppError, call, errorMessage } from '@/lib/ipc'

// One secret setting: saved on its own, after the app asks; the value is never shown again.
const props = defineProps<{
  addonId: string
  field: SettingField
  /** The host it is saved for. */
  savedFor: string | null
  /** The address in the form is not saved yet. */
  addressEdited: boolean
}>()
const emit = defineEmits<{ changed: [addon: AddonInfo] }>()

const { t } = useI18n()
const value = ref('')
const replacing = ref(false)
const busy = ref(false)

async function run(action: () => Promise<AddonInfo>) {
  busy.value = true
  try {
    emit('changed', await action())
    value.value = ''
    replacing.value = false
  } catch (err) {
    // Declined in the app's own question: nothing to report.
    if (err instanceof AppError && err.code === 'cancelled') return
    if (err instanceof AppError && err.code === 'addon_address_missing') toast.error(t('addons.secret.addressMissing'))
    else if (err instanceof AppError && err.code === 'addon_address_insecure') toast.error(t('addons.secret.addressInsecure'))
    else toast.error(errorMessage(err))
  } finally {
    busy.value = false
  }
}

const save = () => value.value.trim() && !props.addressEdited && run(() => call(commands.addonSecretSet(props.addonId, props.field.key, value.value)))
const clear = () => run(() => call(commands.addonSecretClear(props.addonId, props.field.key)))
</script>

<template>
  <div class="grid gap-2">
    <Label :for="`secret-${field.key}`">{{ field.label }}</Label>
    <div v-if="savedFor && !replacing" class="flex flex-wrap items-center gap-2 text-sm">
      <span class="min-w-0 flex-1 break-all">{{ $t('addons.secret.savedFor', { host: savedFor }) }}</span>
      <Button type="button" size="sm" variant="outline" :disabled="busy" @click="replacing = true">{{ $t('addons.secret.replace') }}</Button>
      <Button type="button" size="sm" variant="outline" :disabled="busy" @click="clear">{{ $t('addons.secret.clear') }}</Button>
    </div>
    <div v-else class="flex items-center gap-2">
      <Input :id="`secret-${field.key}`" v-model="value" type="password" autocomplete="off" class="min-w-0 flex-1" @keydown.enter.prevent="save" />
      <Button type="button" size="sm" :disabled="busy || addressEdited || !value.trim()" @click="save">{{ $t('addons.secret.save') }}</Button>
      <Button v-if="replacing" type="button" size="sm" variant="ghost" @click="((replacing = false), (value = ''))">{{ $t('common.cancel') }}</Button>
    </div>
    <p v-if="addressEdited" class="text-xs text-muted-foreground">{{ $t('addons.secret.saveSettingsFirst') }}</p>
    <p v-if="field.description" class="text-xs text-muted-foreground">{{ field.description }}</p>
  </div>
</template>
