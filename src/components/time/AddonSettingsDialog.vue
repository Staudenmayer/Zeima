<script setup lang="ts">
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { toast } from 'vue-sonner'
import { commands, type AddonInfo } from '@/bindings'
import { Button } from '@/components/ui/button'
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Switch } from '@/components/ui/switch'
import { addressEdited, plainSettings, savedFor, secretsMissing } from '@/lib/addonSecrets'
import { call, errorMessage } from '@/lib/ipc'
import AddonOrgAccess from './AddonOrgAccess.vue'
import AddonSecretField from './AddonSecretField.vue'

// The settings form an addon declares in addon.toml.
const props = defineProps<{ addon: AddonInfo | null }>()
const open = defineModel<boolean>('open', { required: true })
const emit = defineEmits<{ saved: [] }>()

const { t } = useI18n()
const values = ref<Record<string, string>>({})
const saving = ref(false)
/** The add-on as the last command returned it (saved address and secrets). */
const current = ref<AddonInfo | null>(null)

/** What the form shows for the saved settings. */
function formValues(addon: AddonInfo | null): Record<string, string> {
  const saved = addon?.record.settings ?? {}
  return Object.fromEntries(
    (addon?.manifest?.settings ?? []).map((f) => [f.key, saved[f.key] ?? f.default ?? (f.type === 'boolean' ? 'false' : '')]),
  )
}

watch(open, (isOpen) => {
  current.value = isOpen ? props.addon : null
  if (isOpen) values.value = formValues(props.addon)
})

function changed(addon: AddonInfo) {
  current.value = addon
  emit('saved')
}

async function save() {
  if (!props.addon) return
  saving.value = true
  try {
    const fields = props.addon.manifest?.settings ?? []
    const first = !!current.value && secretsMissing(current.value)
    current.value = await call(commands.addonSaveSettings(props.addon.record.id, plainSettings(fields, values.value)))
    // A secret goes with the address just saved: keep the form open to enter it.
    if (!(first && secretsMissing(current.value))) open.value = false
    toast.success(t('common.saved'))
    emit('saved')
  } catch (err) {
    toast.error(errorMessage(err))
  } finally {
    saving.value = false
  }
}
</script>

<template>
  <Dialog v-model:open="open">
    <DialogContent v-if="addon?.manifest" :aria-describedby="undefined" class="max-h-[90vh] overflow-y-auto sm:max-w-lg">
      <DialogHeader>
        <DialogTitle>{{ $t('addons.settingsTitle', { name: addon.manifest.name }) }}</DialogTitle>
      </DialogHeader>
      <form class="grid gap-4" @submit.prevent="save">
        <div v-for="field in (addon.manifest.settings ?? [])" :key="field.key" class="grid gap-2">
          <AddonSecretField
            v-if="field.type === 'secret'"
            :addon-id="addon.record.id"
            :field="field"
            :saved-for="savedFor(current, field.key)"
            :address-edited="addressEdited(field, values, formValues(current))"
            @changed="changed"
          />
          <template v-else-if="field.type === 'boolean'">
            <label class="flex items-center justify-between gap-3 text-sm">
              <span>{{ field.label }}</span>
              <Switch
                :model-value="values[field.key] === 'true'"
                @update:model-value="values[field.key] = $event ? 'true' : 'false'"
              />
            </label>
          </template>
          <template v-else>
            <Label :for="`setting-${field.key}`">{{ field.label }}<span v-if="field.required"> *</span></Label>
            <Select v-if="field.type === 'select'" v-model="values[field.key]">
              <SelectTrigger :id="`setting-${field.key}`" class="w-full"><SelectValue /></SelectTrigger>
              <SelectContent>
                <SelectItem v-for="o in field.options" :key="o.value" :value="o.value">{{ o.label }}</SelectItem>
              </SelectContent>
            </Select>
            <Input
              v-else
              :id="`setting-${field.key}`"
              v-model="values[field.key]"
              :type="field.type === 'password' ? 'password' : 'text'"
              :inputmode="field.type === 'number' ? 'decimal' : undefined"
              :required="field.required"
              autocomplete="off"
            />
          </template>
          <p v-if="field.description && field.type !== 'secret'" class="text-xs text-muted-foreground">{{ field.description }}</p>
        </div>
        <AddonOrgAccess v-if="current?.manifest?.org_entries" :addon="current" @changed="changed" />
        <DialogFooter>
          <Button type="button" variant="outline" @click="open = false">{{ $t('common.cancel') }}</Button>
          <Button type="submit" :disabled="saving">{{ $t('common.save') }}</Button>
        </DialogFooter>
      </form>
    </DialogContent>
  </Dialog>
</template>
