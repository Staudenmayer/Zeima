<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { toast } from 'vue-sonner'
import { Copy } from '@lucide/vue'
import { commands, type AddonInfo, type AddonOAuthSetup, type OAuthProvider } from '@/bindings'
import { Button } from '@/components/ui/button'
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { clientIdProblem, hasPackagedClientId, isMicrosoftProvider, redirectAddress, tenantProblem } from '@/lib/addonAccounts'
import { AppError, call, errorMessage } from '@/lib/ipc'

// The app registration an addon's account signs in with. The app itself asks
// for confirmation before it stores anything.
const props = defineProps<{ addon: AddonInfo | null; provider: OAuthProvider | null; setup: AddonOAuthSetup | null }>()
const open = defineModel<boolean>('open', { required: true })
const emit = defineEmits<{ saved: [addon: AddonInfo] }>()

const { t } = useI18n()
const clientId = ref('')
const tenant = ref('')
const submitted = ref(false)
const saving = ref(false)
/** What the app refused, by field. */
const refused = ref<{ field: string | null; message: string } | null>(null)

watch(open, (isOpen) => {
  if (!isOpen) return
  const user = props.setup?.source === 'user'
  // Only what the person entered is filled in; the package's values stay placeholders.
  clientId.value = user && props.setup?.clientId !== props.provider?.client_id ? (props.setup?.clientId ?? '') : ''
  const standard = props.provider?.configurable?.tenant?.default
  tenant.value = user && props.setup?.tenant !== standard ? (props.setup?.tenant ?? '') : ''
  submitted.value = false
  refused.value = null
})
watch([clientId, tenant], () => (refused.value = null))

const microsoft = computed(() => !!props.provider && isMicrosoftProvider(props.provider))
const redirect = computed(() => (props.provider ? redirectAddress(props.provider) : ''))
const scopes = computed(() => props.provider?.scopes?.join(', ') ?? '')

const clientIdError = computed(() => {
  if (!props.provider || !props.setup?.clientIdConfigurable) return null
  const problem = clientIdProblem(clientId.value, props.provider.configurable?.client_id_format ?? 'uuid', !hasPackagedClientId(props.provider))
  if (problem && (submitted.value || problem !== 'required')) return t(`addons.setup.problem.${problem}`)
  return refused.value?.field === 'client_id' ? refused.value.message : null
})
const tenantError = computed(() => {
  if (!props.provider || !props.setup?.tenantSupported) return null
  const problem = tenantProblem(tenant.value, !props.provider.configurable?.tenant?.default)
  if (problem && (submitted.value || problem !== 'required')) return t(`addons.setup.problem.${problem}`)
  return refused.value?.field === 'tenant' ? refused.value.message : null
})

async function copyRedirect() {
  try {
    await navigator.clipboard.writeText(redirect.value)
    toast.success(t('addons.setup.copied'))
  } catch {
    toast.error(t('addons.setup.copyFailed'))
  }
}

async function send(request: () => ReturnType<typeof commands.addonOauthReset>) {
  saving.value = true
  refused.value = null
  try {
    const next = await call(request())
    open.value = false
    toast.success(t('common.saved'))
    emit('saved', next)
  } catch (err) {
    // "No" in the app's own question: the form stays as it is.
    if (err instanceof AppError && err.code === 'cancelled') return
    if (err instanceof AppError && (err.field === 'client_id' || err.field === 'tenant')) refused.value = { field: err.field, message: err.message }
    else toast.error(errorMessage(err))
  } finally {
    saving.value = false
  }
}

function save() {
  submitted.value = true
  if (!props.addon || !props.provider || clientIdError.value || tenantError.value) return
  const { id } = props.addon.record
  const providerId = props.provider.id
  void send(() => commands.addonOauthConfigure(id, providerId, clientId.value.trim(), tenant.value.trim() || null))
}

function reset() {
  if (!props.addon || !props.provider) return
  const { id } = props.addon.record
  const providerId = props.provider.id
  void send(() => commands.addonOauthReset(id, providerId))
}
</script>

<template>
  <Dialog v-model:open="open">
    <DialogContent v-if="provider && setup" :aria-describedby="undefined" class="max-h-[90vh] overflow-y-auto sm:max-w-lg">
      <DialogHeader>
        <DialogTitle>{{ $t('addons.setup.title', { name: provider.name }) }}</DialogTitle>
      </DialogHeader>

      <div class="grid gap-2 rounded-md bg-muted/40 p-3 text-sm">
        <template v-if="microsoft">
          <p>{{ $t('addons.setup.microsoft.intro') }}</p>
          <ol class="grid list-decimal gap-1 pl-5">
            <li>{{ $t('addons.setup.microsoft.register') }}</li>
            <li>{{ $t('addons.setup.microsoft.accountTypes') }}</li>
            <li>{{ $t('addons.setup.microsoft.platform') }}</li>
            <li>{{ $t('addons.setup.microsoft.publicClient') }}</li>
            <li>{{ $t('addons.setup.microsoft.permissions', { scopes }) }}</li>
            <li>{{ $t('addons.setup.microsoft.copyIds') }}</li>
          </ol>
        </template>
        <p v-else>{{ $t('addons.setup.generic', { name: provider.name, scopes: scopes || '–' }) }}</p>
        <div class="flex flex-wrap items-center gap-2">
          <span class="text-muted-foreground">{{ $t('addons.setup.redirectUri') }}</span>
          <code class="font-mono text-xs">{{ redirect }}</code>
          <Button type="button" size="sm" variant="ghost" @click="copyRedirect"><Copy /> {{ $t('addons.setup.copy') }}</Button>
        </div>
      </div>

      <form class="grid gap-4" novalidate @submit.prevent="save">
        <div v-if="setup.clientIdConfigurable" class="grid gap-2">
          <Label for="account-client-id">{{ $t(microsoft ? 'addons.setup.microsoft.clientId' : 'addons.setup.clientId') }}</Label>
          <Input
            id="account-client-id"
            v-model="clientId"
            class="font-mono"
            autocomplete="off"
            spellcheck="false"
            :placeholder="hasPackagedClientId(provider) ? provider.client_id : ''"
            :aria-invalid="!!clientIdError"
          />
          <p v-if="clientIdError" class="text-xs text-destructive" role="alert">{{ clientIdError }}</p>
        </div>
        <div v-if="setup.tenantSupported" class="grid gap-2">
          <Label for="account-tenant">{{ $t(microsoft ? 'addons.setup.microsoft.tenant' : 'addons.setup.tenant') }}</Label>
          <Input
            id="account-tenant"
            v-model="tenant"
            class="font-mono"
            autocomplete="off"
            spellcheck="false"
            :placeholder="provider.configurable?.tenant?.default ?? ''"
            :aria-invalid="!!tenantError"
          />
          <p v-if="tenantError" class="text-xs text-destructive" role="alert">{{ tenantError }}</p>
          <p v-if="microsoft" class="text-xs text-muted-foreground">{{ $t('addons.setup.microsoft.tenantHint') }}</p>
        </div>
        <p class="text-xs text-muted-foreground">{{ $t('addons.setup.signsOut') }}</p>
        <DialogFooter>
          <Button v-if="setup.source === 'user'" type="button" variant="ghost" class="sm:mr-auto" :disabled="saving" @click="reset">{{ $t('addons.setup.reset') }}</Button>
          <Button type="button" variant="outline" @click="open = false">{{ $t('common.cancel') }}</Button>
          <Button type="submit" :disabled="saving">{{ $t('common.save') }}</Button>
        </DialogFooter>
      </form>
    </DialogContent>
  </Dialog>
</template>
