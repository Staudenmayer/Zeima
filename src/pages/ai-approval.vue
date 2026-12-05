<script setup lang="ts">
import { computed, onMounted, onScopeDispose, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { commands, events, type ApprovalAnswer, type ApprovalRequest } from '@/bindings'
import AiApprovalView from '@/components/time/AiApprovalView.vue'
import { call, callOrToast } from '@/lib/ipc'

// Runs in its own small always-on-top window (see src-tauri/src/windows.rs): the oldest waiting request. The backend
// refuses an answer in the first 600 ms and decides everything else.
definePage({ meta: { layout: 'bare' } })

const { t } = useI18n()
const pending = ref<ApprovalRequest[]>([])
const now = ref(Date.now())
/** The arming delay of the request on screen; its buttons stay off until it is over. */
const ARMING_MS = 600
const armed = ref(false)
let armTimer: ReturnType<typeof setTimeout> | undefined
let shownId: string | undefined

const current = computed(() => pending.value[0])
const seconds = computed(() => (current.value ? Math.max(0, Math.round((current.value.expiresAt - now.value) / 1000)) : 0))

function arm() {
  const id = current.value?.id
  if (id === shownId) return
  shownId = id
  armed.value = false
  clearTimeout(armTimer)
  if (id) armTimer = setTimeout(() => (armed.value = true), ARMING_MS)
}

async function load() {
  pending.value = await call(commands.mcpApprovalPending()).catch(() => [])
  arm()
}

async function answer(a: ApprovalAnswer) {
  const id = current.value?.id
  if (!id) return
  await callOrToast(commands.mcpApprovalAnswer(id, a))
  await load()
}

onMounted(load)
const tick = setInterval(() => (now.value = Date.now()), 1000)
const unlistenRequested = events.mcpApprovalRequested.listen(() => void load())
const unlistenResolved = events.mcpApprovalResolved.listen(() => void load())
onScopeDispose(() => {
  clearInterval(tick)
  clearTimeout(armTimer)
  void unlistenRequested.then((fn) => fn())
  void unlistenResolved.then((fn) => fn())
})
</script>

<template>
  <AiApprovalView v-if="current" :request="current" :waiting="pending.length - 1" :seconds="seconds" :armed="armed" @answer="answer" />
  <div v-else class="flex h-full bg-popover p-4 text-popover-foreground">
    <p class="m-auto text-sm text-muted-foreground">{{ t('aiApproval.empty') }}</p>
  </div>
</template>
