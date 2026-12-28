<!-- "Timer" on phone, "Today" (a dashboard) on tablet. -->
<script setup lang="ts">
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { useToday } from '@/composables/useToday'
import { dayRange } from '@/lib/time'
import { useSettingsStore } from '@/stores/settings'
import { useWorkStore } from '@/stores/work'
import EmptyState from '../components/EmptyState.vue'
import EntryCard from '../components/EntryCard.vue'
import QuickStart from '../components/QuickStart.vue'
import { useIsTablet } from '../composables/useLayout'
import { useWeek } from '../composables/useWeek'
import TabletDashboard from './TabletDashboard.vue'

const { t } = useI18n()
const tablet = useIsTablet()
const settings = useSettingsStore()
const work = useWorkStore()
const today = useToday()
const week = useWeek(today)

const range = computed(() => dayRange(today.value))
const entries = computed(() => week.entriesOn(range.value))
const total = computed(() => week.totalMs(range.value))
const target = computed(() => week.targetMs(today.value))
const pct = computed(() => (target.value ? Math.min(100, (total.value / target.value) * 100) : 0))
const weekTotal = computed(() => week.totalMs(week.range.value))
const flexMs = computed(() => (work.balance ? work.balance.untilYesterdayMs + work.balance.todayMs : null))
</script>

<template>
  <div class="mx-auto grid max-w-3xl grid-cols-[minmax(0,1fr)] gap-5">
    <section v-if="tablet" class="t-panel" :aria-label="t('dashboard.today')">
      <div class="t-mut flex justify-between text-sm">
        <span>{{ t('dashboard.today') }}</span>
        <span v-if="target">{{ t('dashboard.ofTarget', { target: settings.formatDuration(target) }) }}</span>
      </div>
      <div class="t-mono my-2 text-5xl font-semibold">{{ settings.formatDuration(total) }}</div>
      <div v-if="target" class="t-track" role="progressbar" :aria-valuenow="Math.round(pct)" aria-valuemin="0" aria-valuemax="100" :aria-label="t('dashboard.today')">
        <span :style="{ width: `${pct}%` }" />
      </div>
      <dl class="t-mut mt-3 flex flex-wrap gap-x-5 text-sm">
        <div class="flex gap-1.5">
          <dt>{{ t('dashboard.thisWeek') }}</dt>
          <dd class="t-mono font-semibold" style="color: var(--t-fg)">{{ settings.formatDuration(weekTotal) }}</dd>
        </div>
        <div v-if="flexMs !== null" class="flex gap-1.5">
          <dt>{{ t('touch.flexitime') }}</dt>
          <dd class="t-mono font-semibold" style="color: var(--t-fg)">{{ settings.formatSigned(flexMs) }} h</dd>
        </div>
      </dl>
    </section>

    <QuickStart />

    <section aria-labelledby="t-today">
      <div class="mb-2 flex items-baseline justify-between">
        <h2 id="t-today" class="t-h2">{{ t(tablet ? 'touch.todaysEntries' : 'dashboard.today') }}</h2>
        <span v-if="!tablet" class="t-mut text-sm">
          <span class="t-mono font-semibold" style="color: var(--t-fg)">{{ settings.formatDuration(total) }}</span>
          <span v-if="target" class="ml-1">{{ t('touch.ofHours', { target: settings.formatDuration(target) }) }}</span>
        </span>
      </div>
      <div v-if="!tablet && target" class="t-track mb-3" role="progressbar" :aria-valuenow="Math.round(pct)" aria-valuemin="0" aria-valuemax="100" :aria-label="t('dashboard.today')">
        <span :style="{ width: `${pct}%` }" />
      </div>
      <ul v-if="entries.length" class="grid gap-2.5">
        <li v-for="e in entries" :key="e.id"><EntryCard :entry="e" /></li>
      </ul>
      <EmptyState v-else-if="!week.loading.value" :text="t('touch.nothingToday')" />
    </section>

    <TabletDashboard v-if="tablet" :week="week" />
  </div>
</template>
