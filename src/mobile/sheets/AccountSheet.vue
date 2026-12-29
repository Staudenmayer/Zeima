<script setup lang="ts">
import { computed } from 'vue'
import AccountContent from '../account/AccountContent.vue'
import BottomSheet from '../components/BottomSheet.vue'
import { sheets } from '../composables/sheets'

const open = computed({ get: () => sheets.account, set: (v) => (sheets.account = v) })
</script>

<template>
  <BottomSheet v-model:open="open" :title="$t('touch.account.title')">
    <AccountContent v-if="open" @leave="open = false" />
  </BottomSheet>
</template>
