<!-- Signed in: who, and signing out. Signed out: server address and sign-in, which the browser finishes. -->
<script setup lang="ts">
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { useAccountStore } from '@/stores/account'
import ConfirmSheet from '../components/ConfirmSheet.vue'
import { useSignIn, useSignInPanel } from '../composables/useSignIn'
import { run } from '../composables/toast'

const { t } = useI18n()
const account = useAccountStore()
const { pending, error, start, cancel, openAgain } = useSignIn()
useSignInPanel()
const who = computed(() => account.status.user?.email ?? account.status.user?.name ?? '')
const leaving = ref(false)
</script>

<template>
  <div v-if="account.status.signedIn" class="grid gap-3">
    <div class="t-card">
      <p class="font-medium">{{ t('account.signedInBox') }}</p>
      <p class="t-mut break-all">{{ who }}</p>
      <p class="t-mut text-sm break-all">{{ account.status.serverUrl }}</p>
    </div>
    <button type="button" class="t-btn t-btn-danger" @click="leaving = true">{{ t('account.signOut') }}</button>
    <ConfirmSheet v-model:open="leaving" :title="t('account.signOut')" :confirm-label="t('account.signOut')" danger @confirm="run(account.signOut)" />
  </div>

  <div v-else-if="pending" class="t-card grid gap-3" role="status">
    <p class="font-semibold">{{ t('touch.account.waiting') }}</p>
    <p class="t-mut text-sm">{{ t('account.waiting') }}</p>
    <button type="button" class="t-btn" @click="openAgain">{{ t('touch.account.openAgain') }}</button>
    <button type="button" class="t-btn t-btn-plain" @click="cancel">{{ t('common.cancel') }}</button>
  </div>

  <form v-else class="grid gap-3" @submit.prevent="start">
    <label class="block">
      <span class="t-mut mb-1 block text-sm">{{ t('account.server') }}</span>
      <input
        v-model="account.serverDraft"
        class="t-input"
        inputmode="url"
        autocapitalize="none"
        autocomplete="off"
        spellcheck="false"
        enterkeyhint="go"
        :placeholder="t('account.serverPlaceholder')"
      />
    </label>
    <p v-if="error" class="text-sm break-words" role="alert" style="color: var(--t-danger)">{{ error }}</p>
    <button type="submit" class="t-btn" :disabled="!account.serverDraft.trim()">{{ t('account.signIn') }}</button>
  </form>
</template>
