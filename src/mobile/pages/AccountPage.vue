<!-- "Account & settings" as a page (phones; tablets open it as a dialog from the avatar). -->
<script setup lang="ts">
import AccountContent from '../account/AccountContent.vue'
import { sheets } from '../composables/sheets'
import { useTouchNav } from '../composables/useTouchNav'

const { goTo } = useTouchNav()
</script>

<template>
  <div class="mx-auto max-w-xl">
    <AccountContent standalone @leave="goTo(sheets.accountFrom)" />
  </div>
</template>
