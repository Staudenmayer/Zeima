<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { toast } from 'vue-sonner'
import { AlertTriangle, CircleCheck, Download, Globe, KeyRound, Loader2, Lock, Plus, Puzzle, Settings2, Trash2 } from '@lucide/vue'
import { commands, type AddonInfo, type AddonOAuthSetup, type AddonPackage, type OAuthProvider, type OrgRule, type RegistryAddon } from '@/bindings'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Switch } from '@/components/ui/switch'
import AddonAccountDialog from '@/components/time/AddonAccountDialog.vue'
import AddonConsentDialog from '@/components/time/AddonConsentDialog.vue'
import RegistryDialog from '@/components/time/RegistryDialog.vue'
import SignatureBadge from '@/components/time/SignatureBadge.vue'
import AddonSettingsDialog from '@/components/time/AddonSettingsDialog.vue'
import ConfirmDialog from '@/components/time/ConfirmDialog.vue'
import EmptyState from '@/components/time/EmptyState.vue'
import PageHeader from '@/components/time/PageHeader.vue'
import { addonControls, PERMISSION_KEYS } from '@/lib/addons'
import { AppError, call, errorMessage } from '@/lib/ipc'

definePage({ meta: { titleKey: 'nav.addons' } })


/** Hosts the addon may reach because of an address in its settings. */
function hostsFromSettings(addon: AddonInfo): string[] {
  const hosts: string[] = []
  for (const key of addon.manifest?.host_settings ?? []) {
    const value = addon.record.settings?.[key]
    if (!value) continue
    const rest = value.trim().split('://').pop() ?? ''
    const host = rest.split('@').pop()?.split(/[/?#:]/)[0]?.toLowerCase()
    if (host && host.includes('.') && !hosts.includes(host)) hosts.push(host)
  }
  return hosts
}

const { t } = useI18n()
const addons = ref<AddonInfo[]>([])

async function load() {
  try {
    addons.value = await call(commands.addonList())
    await Promise.all(addons.value.map(loadSetups))
  } catch (err) {
    toast.error(errorMessage(err))
  }
}

// What the server offers, and what the person's organizations allow.
const available = ref<RegistryAddon[]>([])
const registryError = ref<string | null>(null)
const rules = ref<OrgRule[]>([])
async function loadRegistry() {
  try {
    const view = await call(commands.addonRegistry())
    available.value = view.addons
    registryError.value = view.error
  } catch (err) {
    registryError.value = errorMessage(err)
  }
}
async function loadRules() {
  try {
    rules.value = await call(commands.addonRules())
    await load()
  } catch {
    // the rules of last time stay
  }
}
onMounted(() => {
  void load().then(() => Promise.all([loadRegistry(), loadRules()]))
})

const offering = ref<RegistryAddon | null>(null)
const offeringOpen = ref(false)
function offer(addon: RegistryAddon) {
  offering.value = addon
  offeringOpen.value = true
}
async function offeredInstalled(name: string) {
  await load()
  await loadRegistry()
  toast.success(t('addons.installed', { name }))
}

// Install: pick a file, show what it asks for, then install.
const pkg = ref<AddonPackage | null>(null)
const consentOpen = ref(false)
async function pick() {
  try {
    const picked = await call(commands.addonPick())
    if (!picked) return
    pkg.value = picked
    consentOpen.value = true
  } catch (err) {
    toast.error(errorMessage(err))
  }
}
async function installed() {
  await load()
  toast.success(t('addons.installed', { name: pkg.value?.manifest.name ?? '' }))
}

async function setEnabled(addon: AddonInfo, enabled: boolean) {
  try {
    const next = await call(commands.addonSetEnabled(addon.record.id, enabled))
    replace(next)
    if (next.error) toast.error(next.error)
  } catch (err) {
    toast.error(errorMessage(err))
  }
}

const settingsFor = ref<AddonInfo | null>(null)
const settingsOpen = ref(false)
function openSettings(addon: AddonInfo) {
  settingsFor.value = addon
  settingsOpen.value = true
}

function replace(next: AddonInfo) {
  addons.value = addons.value.map((a) => (a.record.id === next.record.id ? next : a))
}

// The app registration of each account, by addon id.
const setups = ref<Record<string, AddonOAuthSetup[]>>({})
async function loadSetups(addon: AddonInfo) {
  if (!addonControls(addon).accounts) return
  try {
    setups.value[addon.record.id] = await call(commands.addonOauthConfig(addon.record.id))
  } catch (err) {
    toast.error(errorMessage(err))
  }
}
function setupOf(addon: AddonInfo, provider: OAuthProvider) {
  return setups.value[addon.record.id]?.find((s) => s.providerId === provider.id) ?? null
}
function isConfigured(addon: AddonInfo, provider: OAuthProvider) {
  return setupOf(addon, provider)?.configured ?? !addon.needsSetup
}
function isConfigurable(addon: AddonInfo, provider: OAuthProvider) {
  const setup = setupOf(addon, provider)
  return !!setup && (setup.clientIdConfigurable || setup.tenantSupported)
}

const settingUp = ref<{ addon: AddonInfo; provider: OAuthProvider; setup: AddonOAuthSetup } | null>(null)
const setupOpen = ref(false)
function openSetup(addon: AddonInfo, provider: OAuthProvider) {
  const setup = setupOf(addon, provider)
  if (!setup) return
  settingUp.value = { addon, provider, setup }
  setupOpen.value = true
}
async function setupSaved(next: AddonInfo) {
  replace(next)
  await loadSetups(next)
}

// Accounts: sign-in runs in the browser; the call resolves when it is done.
/** `addonId/providerId` of the sign-in in progress. */
const signingIn = ref<string | null>(null)
async function connect(addon: AddonInfo, provider: OAuthProvider) {
  signingIn.value = `${addon.record.id}/${provider.id}`
  try {
    replace(await call(commands.addonOauthConnect(addon.record.id, provider.id)))
    toast.success(t('addons.connectedToast', { name: provider.name }))
  } catch (err) {
    if (!(err instanceof AppError && err.code === 'cancelled')) toast.error(errorMessage(err))
  } finally {
    signingIn.value = null
  }
}
function cancelSignIn(addon: AddonInfo) {
  void call(commands.addonOauthCancel(addon.record.id)).catch(() => {})
}

const disconnecting = ref<{ addon: AddonInfo; provider: OAuthProvider } | null>(null)
const disconnectOpen = ref(false)
function askDisconnect(addon: AddonInfo, provider: OAuthProvider) {
  disconnecting.value = { addon, provider }
  disconnectOpen.value = true
}
async function disconnect() {
  const d = disconnecting.value
  if (!d) return
  try {
    replace(await call(commands.addonOauthDisconnect(d.addon.record.id, d.provider.id)))
  } catch (err) {
    toast.error(errorMessage(err))
  }
}

const removing = ref<AddonInfo | null>(null)
const confirmOpen = ref(false)
function askRemove(addon: AddonInfo) {
  removing.value = addon
  confirmOpen.value = true
}
async function remove() {
  if (!removing.value) return
  try {
    await call(commands.addonUninstall(removing.value.record.id))
    await load()
  } catch (err) {
    toast.error(errorMessage(err))
  }
}
</script>

<template>
  <PageHeader :title="$t('nav.addons')">
    <Button @click="pick"><Plus /> {{ $t('addons.installFromFile') }}</Button>
  </PageHeader>

  <div v-if="rules.length" class="mb-3 grid max-w-4xl gap-1 rounded-lg border bg-muted/30 p-3 text-sm">
    <p class="flex items-center gap-2 font-medium"><Lock class="size-4" /> {{ $t('addons.rulesTitle') }}</p>
    <p v-for="r in rules" :key="r.orgId" class="text-muted-foreground">
      {{ $t(r.mode === 'allowlist' ? 'addons.ruleAllowlist' : 'addons.ruleOpen', { org: r.orgName }) }}
      <template v-if="r.requireSigned"> {{ $t('addons.ruleSigned') }}</template>
    </p>
  </div>

  <EmptyState v-if="addons.length === 0" :icon="Puzzle" :text="$t('addons.empty')">
    <Button variant="outline" @click="pick"><Plus /> {{ $t('addons.installFromFile') }}</Button>
  </EmptyState>

  <div v-else class="grid max-w-4xl gap-3">
    <article v-for="addon in addons" :key="addon.record.id" class="grid gap-3 rounded-lg border p-4">
      <div class="flex items-start gap-3">
        <div class="flex size-9 shrink-0 items-center justify-center rounded-md bg-muted">
          <Puzzle class="size-4 text-muted-foreground" />
        </div>
        <div class="min-w-0 flex-1">
          <h2 class="font-medium">{{ addon.manifest?.name ?? addon.record.id }}</h2>
          <p class="text-xs text-muted-foreground">
            {{ $t('addons.byAuthor', { version: addon.record.version, author: addon.manifest?.author ?? '?' }) }}
            · <span class="font-mono">{{ addon.record.id }}</span>
          </p>
          <SignatureBadge :signature="addon.signature" class="mt-0.5" />
          <p v-if="addon.manifest?.description" class="mt-1 text-sm">{{ addon.manifest.description }}</p>
        </div>
        <div class="flex items-center gap-1">
          <Button
            v-if="addonControls(addon).settings"
            size="icon"
            variant="ghost"
            :title="$t('addons.settings')"
            @click="openSettings(addon)"
          ><Settings2 /></Button>
          <Button size="icon" variant="ghost" :title="$t('addons.uninstall')" @click="askRemove(addon)"><Trash2 /></Button>
          <Switch
            v-if="addonControls(addon).toggle"
            class="ml-2"
            :model-value="addon.record.enabled"
            :aria-label="$t('addons.enabled')"
            @update:model-value="setEnabled(addon, $event)"
          />
        </div>
      </div>

      <div v-if="addon.record.granted.length || (addon.manifest?.allowed_hosts ?? []).length || (addon.manifest?.host_settings ?? []).length" class="flex flex-wrap items-center gap-1.5">
        <Badge v-for="p in addon.record.granted" :key="p" variant="secondary">{{ $t(`addons.permissionShort.${PERMISSION_KEYS[p]}`) }}</Badge>
        <template v-if="addon.record.granted.includes('network')">
          <Globe class="ml-1 size-3.5 text-muted-foreground" />
          <span class="font-mono text-xs text-muted-foreground">{{ [...(addon.manifest?.allowed_hosts ?? []), ...hostsFromSettings(addon)].join(', ') }}</span>
        </template>
      </div>

      <div v-if="addon.paused" class="flex items-start gap-2 rounded-md bg-amber-500/10 p-2 text-sm text-amber-800 dark:text-amber-300">
        <Lock class="mt-0.5 size-4 shrink-0" />
        <div>
          <p class="font-medium">{{ $t('addons.paused.title') }}</p>
          <p>{{ $t('addons.paused.body') }}</p>
        </div>
      </div>

      <section v-if="addonControls(addon).accounts" class="grid gap-1.5" :aria-label="$t('addons.accounts')">
        <div
          v-for="provider in addon.manifest?.oauth ?? []"
          :key="provider.id"
          class="flex flex-wrap items-center gap-2 rounded-md bg-muted/40 px-3 py-2 text-sm"
        >
          <KeyRound class="size-4 shrink-0 text-muted-foreground" />
          <span class="font-medium">{{ provider.name }}</span>
          <Badge v-if="isConfigurable(addon, provider) && isConfigured(addon, provider)" variant="outline">{{ $t(`addons.setup.source.${setupOf(addon, provider)?.source}`) }}</Badge>
          <template v-if="signingIn === `${addon.record.id}/${provider.id}`">
            <span class="flex items-center gap-1.5 text-muted-foreground">
              <Loader2 class="size-3.5 animate-spin" /> {{ $t('addons.waitingForSignIn') }}
            </span>
            <Button size="sm" variant="ghost" class="ml-auto" @click="cancelSignIn(addon)">{{ $t('common.cancel') }}</Button>
          </template>
          <template v-else-if="!isConfigured(addon, provider)">
            <span class="text-amber-700 dark:text-amber-400">{{ $t('addons.setup.notSetUp') }}</span>
            <span class="ml-auto flex items-center gap-1">
              <Button v-if="addon.connected.includes(provider.id)" size="sm" variant="ghost" :disabled="!addon.loaded" @click="askDisconnect(addon, provider)">{{ $t('addons.disconnect') }}</Button>
              <Button v-if="isConfigurable(addon, provider)" size="sm" variant="outline" @click="openSetup(addon, provider)">{{ $t('addons.setup.setUp') }}</Button>
              <Button size="sm" variant="outline" disabled>{{ $t('addons.connect') }}</Button>
            </span>
          </template>
          <template v-else-if="addon.connected.includes(provider.id)">
            <span class="flex items-center gap-1 text-green-700 dark:text-green-400">
              <CircleCheck class="size-3.5" /> {{ $t('addons.connected') }}
            </span>
            <span class="ml-auto flex items-center gap-1">
              <Button v-if="isConfigurable(addon, provider)" size="sm" variant="ghost" @click="openSetup(addon, provider)">{{ $t('addons.setup.change') }}</Button>
              <Button size="sm" variant="ghost" @click="askDisconnect(addon, provider)">{{ $t('addons.disconnect') }}</Button>
            </span>
          </template>
          <template v-else>
            <span class="text-muted-foreground">{{ $t('addons.notConnected') }}</span>
            <span class="ml-auto flex items-center gap-1">
              <Button v-if="isConfigurable(addon, provider)" size="sm" variant="ghost" @click="openSetup(addon, provider)">{{ $t('addons.setup.change') }}</Button>
              <Button
                size="sm"
                variant="outline"
                :disabled="!addon.loaded || signingIn !== null"
                @click="connect(addon, provider)"
              >{{ $t('addons.connect') }}</Button>
            </span>
          </template>
        </div>
      </section>

      <p v-if="addon.blocked" class="flex items-start gap-2 rounded-md bg-amber-500/10 p-2 text-sm text-amber-800 dark:text-amber-300">
        <Lock class="mt-0.5 size-4 shrink-0" />
        <span>{{ addon.blocked }}</span>
      </p>
      <p v-else-if="addon.error" class="flex items-start gap-2 rounded-md bg-destructive/10 p-2 text-sm text-destructive">
        <AlertTriangle class="mt-0.5 size-4 shrink-0" />
        <span class="break-all">{{ addon.error }}</span>
      </p>
    </article>
    <p class="text-xs text-muted-foreground">{{ $t('addons.sandboxHint') }}</p>
  </div>

  <section v-if="available.length" class="mt-8 grid max-w-4xl gap-3">
    <h2 class="text-sm font-medium">{{ $t('addons.fromServer') }}</h2>
    <article v-for="a in available" :key="a.id" class="flex items-start gap-3 rounded-lg border p-4">
      <div class="flex size-9 shrink-0 items-center justify-center rounded-md bg-muted"><Puzzle class="size-4 text-muted-foreground" /></div>
      <div class="min-w-0 flex-1">
        <h3 class="font-medium">{{ a.name }}</h3>
        <p class="text-xs text-muted-foreground">
          {{ $t('addons.byAuthor', { version: a.version, author: a.author || '?' }) }}
          <template v-if="a.signer"> · {{ $t('addons.signature.trusted', { signer: a.signer }) }}</template>
          <template v-else> · {{ $t('addons.signature.unsigned') }}</template>
        </p>
        <p v-if="a.description" class="mt-1 text-sm">{{ a.description }}</p>
        <p v-if="a.blocked" class="mt-1 flex items-start gap-1.5 text-xs text-amber-700 dark:text-amber-400"><Lock class="mt-0.5 size-3.5 shrink-0" /> {{ a.blocked }}</p>
      </div>
      <Button
        size="sm"
        :variant="a.installedVersion === a.version ? 'ghost' : 'outline'"
        :disabled="a.installedVersion === a.version || !a.compatible || !!a.blocked"
        @click="offer(a)"
      >
        <Download />
        {{ a.installedVersion === a.version ? $t('addons.alreadyInstalled') : a.installedVersion ? $t('addons.update') : $t('addons.install') }}
      </Button>
    </article>
  </section>

  <RegistryDialog v-model:open="offeringOpen" :addon="offering" @installed="offeredInstalled" />
  <AddonConsentDialog v-model:open="consentOpen" :pkg="pkg" @installed="installed" />
  <AddonSettingsDialog v-model:open="settingsOpen" :addon="settingsFor" @saved="load" />
  <AddonAccountDialog
    v-model:open="setupOpen"
    :addon="settingUp?.addon ?? null"
    :provider="settingUp?.provider ?? null"
    :setup="settingUp?.setup ?? null"
    @saved="setupSaved"
  />
  <ConfirmDialog
    v-model:open="disconnectOpen"
    :title="$t('addons.disconnectConfirm', { name: disconnecting?.provider.name ?? '' })"
    :confirm-label="$t('addons.disconnect')"
    @confirm="disconnect"
  />
  <ConfirmDialog
    v-model:open="confirmOpen"
    :title="$t('addons.uninstallConfirm', { name: removing?.manifest?.name ?? removing?.record.id ?? '' })"
    @confirm="remove"
  />
</template>
