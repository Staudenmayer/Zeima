<!-- Account and sync: sign in or out, sync state, Sync now, the first-sign-in choice and conflicts. -->
<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { toast } from 'vue-sonner'
import { commands, type ConflictField, type ConflictView, type JoinStrategy } from '@/bindings'
import { call } from '@/lib/ipc'
import { useAccountStore } from '@/stores/account'
import { useSettingsStore } from '@/stores/settings'
import ConfirmSheet from '../components/ConfirmSheet.vue'
import { run } from '../composables/toast'
import { syncErrorDetail } from '../lib/errorText'
import SignInPanel from './SignInPanel.vue'

const { t, locale } = useI18n()
const account = useAccountStore()
const settings = useSettingsStore()
const busy = ref(false)
const replacing = ref(false)

onMounted(async () => {
  await account.load()
  await account.loadSync()
})

const summary = computed(() => (account.syncSummary ? t(account.syncSummary.key, account.syncSummary.params ?? {}) : t('sync.waiting')))
const lastSynced = computed(() =>
  account.sync?.lastSyncedAt ? new Date(account.sync.lastSyncedAt).toLocaleString(locale.value, { dateStyle: 'medium', timeStyle: 'short', hour12: settings.hour12 }) : null,
)

const errorDetail = computed(() => (account.sync?.lastError ? syncErrorDetail(account.sync.lastError, account.sync.lastErrorKind) : ''))

async function busyRun(action: () => Promise<unknown>) {
  busy.value = true
  await run(action)
  busy.value = false
}
const join = (s: JoinStrategy) => busyRun(() => account.join(s))
async function retry(c: ConflictView) {
  await busyRun(async () => {
    if (await account.retryConflict(c)) toast.success(t('account.retried'))
    else toast.error(t('account.stillBlocked'))
  })
}

const details = ref(new Map<string, ConflictField[]>())
const keyOf = (c: ConflictView) => `${c.table}:${c.rowId}`
async function toggle(c: ConflictView) {
  const next = new Map(details.value)
  if (!next.delete(keyOf(c))) await run(async () => next.set(keyOf(c), await call(commands.syncConflictDetails(c.table, c.rowId))))
  details.value = next
}
</script>

<template>
  <div class="grid gap-4">
    <SignInPanel />
    <p v-if="!account.status.signedIn" class="t-mut text-sm">{{ t('account.signInHint') }}</p>

    <template v-else-if="account.sync">
      <div v-if="account.sync.joinChoice" class="t-card grid gap-3" style="border-color: var(--t-pri)">
        <p class="font-semibold">{{ t('account.joinTitle') }}</p>
        <p class="t-mut text-sm">{{ t('account.joinText') }}</p>
        <button type="button" class="t-btn" :disabled="busy" @click="join('merge')">{{ t('account.joinMerge') }}</button>
        <button type="button" class="t-btn t-btn-plain" :disabled="busy" @click="replacing = true">{{ t('account.joinReplace') }}</button>
      </div>

      <div class="t-card grid gap-1">
        <p class="font-medium" role="status">{{ summary }}</p>
        <p v-if="lastSynced" class="t-mut text-sm">{{ t('account.lastSynced', { at: lastSynced }) }}</p>
        <p class="t-mut text-sm">{{ t('account.pending', { n: account.sync.pending }) }}</p>
        <p v-if="account.plan" class="t-mut text-sm">{{ t('account.plan', { plan: account.plan.plan }) }}</p>
        <p v-if="account.sync.lastError" class="text-sm break-words" style="color: var(--t-danger)">
          {{ t(`sync.syncError.${account.sync.lastErrorKind ?? 'server'}`) }} {{ errorDetail }}
        </p>
      </div>
      <button type="button" class="t-btn" :disabled="busy || account.sync.syncing" @click="busyRun(account.syncNow)">{{ t('account.syncNow') }}</button>

      <section v-if="account.conflicts.length" class="grid gap-2">
        <h3 class="t-h2">{{ t('account.conflicts', { n: account.sync.conflicts }) }}</h3>
        <article v-for="c in account.conflicts" :key="keyOf(c)" class="t-card grid gap-2">
          <p class="font-medium break-words">{{ c.name ?? c.rowId }} <span class="t-mut font-normal">({{ c.table }})</span></p>
          <p class="t-mut text-sm break-words">{{ c.message }}</p>
          <dl v-if="details.has(keyOf(c))" class="grid gap-2 text-sm">
            <div v-for="f in details.get(keyOf(c))" :key="f.field" :class="{ 'font-semibold': f.differs }">
              <dt>{{ f.field }}</dt>
              <dd class="t-mut break-words">{{ t('account.accountValue') }}: {{ f.server }}</dd>
              <dd class="t-mut break-words">{{ t('account.thisDevice') }}: {{ f.local ?? t('account.notOnDevice') }}</dd>
            </div>
          </dl>
          <div class="flex flex-wrap gap-2">
            <button type="button" class="t-btn t-btn-plain !min-h-11" @click="toggle(c)">{{ t(details.has(keyOf(c)) ? 'account.hideDetails' : 'account.details') }}</button>
            <button type="button" class="t-btn t-btn-plain !min-h-11" :disabled="busy" @click="retry(c)">{{ t('account.retry') }}</button>
            <button type="button" class="t-btn t-btn-plain !min-h-11" :disabled="busy" @click="busyRun(() => account.dismissConflict(c))">{{ t('account.dismiss') }}</button>
          </div>
        </article>
      </section>
    </template>

    <ConfirmSheet
      v-model:open="replacing"
      :title="t('account.joinReplaceConfirm')"
      :description="t('account.joinReplaceDescription')"
      :confirm-label="t('account.joinReplace')"
      danger
      @confirm="join('replace_local')"
    />
  </div>
</template>
