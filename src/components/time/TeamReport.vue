<script setup lang="ts">
import EntryFieldChips from './EntryFieldChips.vue'
import PersonPopover from '@/components/time/PersonPopover.vue'
import UserAvatar from '@/components/time/UserAvatar.vue'
import { computed, onMounted, ref, watch } from 'vue'
import { toast } from 'vue-sonner'
import { Users } from '@lucide/vue'
import { commands, type TeamMember, type TimeEntry } from '@/bindings'
import { Button } from '@/components/ui/button'
import { Card, CardDescription, CardHeader, CardTitle } from '@/components/ui/card'
import MultiFilter, { type FilterOption } from '@/components/time/MultiFilter.vue'
import EmptyState from '@/components/time/EmptyState.vue'
import { formatDuration } from '@/lib/time'
import { call, errorMessage } from '@/lib/ipc'
import { useCostCentersStore } from '@/stores/costCenters'
import { useOrgStore } from '@/stores/org'
import { useTagsStore } from '@/stores/tags'
import { useProjectsStore } from '@/stores/projects'
import { useSettingsStore } from '@/stores/settings'
import { useWorkspaceStore } from '@/stores/workspace'
import SortHead from '@/components/time/SortHead.vue'
import { useSort } from '@/composables/useSort'
import TableToolbar from '@/components/time/TableToolbar.vue'
import { passes, useTableSearch } from '@/composables/useTableSearch'

const org = useOrgStore()
const tags = useTagsStore()
const costCenters = useCostCentersStore()
const projects = useProjectsStore()
const settings = useSettingsStore()
const workspaces = useWorkspaceStore()

const props = defineProps<{ range: { from: number; to: number } }>()

const team = ref<TeamMember[]>([])
const loading = ref(false)
const hours = (ms: number) => formatDuration(ms, settings.settings?.durationFormat ?? 'hm')
const total = computed(() => team.value.reduce((n, m) => n + m.totalMs, 0))
const billable = computed(() => team.value.reduce((n, m) => n + m.billableMs, 0))
const nameOf = (id: string) => org.nameOf(id)
const projectName = (id: string | null) => (id ? (projects.byId.get(id)?.name ?? '') : '')

const DAY = 86_400_000
const currentRange = computed(() => props.range)
const days = computed(() => Math.round((currentRange.value.to - currentRange.value.from) / DAY))
/** The departments a person is in, as the departments list names them. */
const departmentsOf = (userId: string) => org.departments.filter((g) => g.memberIds.includes(userId)).map((g) => g.path)
/** The smallest weekly target of the organization and the person's departments, in minutes. */
function weeklyTarget(userId: string): number | null {
  const mine = departmentsOf(userId)
  const targets = org.policies
    .filter((p) => p.groupPath === null || mine.includes(p.groupPath))
    .map((p) => p.weeklyTargetMinutes)
    .filter((m): m is number => typeof m === 'number' && m > 0)
  return targets.length ? Math.min(...targets) : null
}
/** Tracked minus target for the shown period, in ms; `null` without a target. */
function overtime(m: TeamMember): number | null {
  const target = weeklyTarget(m.userId)
  return target === null ? null : m.totalMs - ((target * 60_000 * days.value) / 7)
}
/** A difference of more than a fifth of the target is worth a look. */
const outlier = (m: TeamMember) => {
  const delta = overtime(m)
  const target = weeklyTarget(m.userId)
  return delta !== null && target !== null && Math.abs(delta) > ((target * 60_000 * days.value) / 7) * 0.2
}
const signed = (ms: number) => `${ms < 0 ? '−' : '+'}${hours(Math.abs(ms))}`
const outliers = computed(() => team.value.filter(outlier))

/** Time per department: the people of each, as far as this device knows them. */
const departmentTotals = computed(() =>
  org.departments
    .map((g) => {
      const people = team.value.filter((m) => g.memberIds.includes(m.userId))
      return { path: g.path, total: people.reduce((n, m) => n + m.totalMs, 0), billable: people.reduce((n, m) => n + m.billableMs, 0), count: people.length }
    })
    .filter((g) => g.count > 0),
)

const tagName = (id: string) => tags.all.find((t) => t.id === id)?.name ?? ''
const costCenterCode = (id: string) => costCenters.all.find((c) => c.id === id)?.code ?? ''

// One person's entries, opened on demand.
const opened = ref<string | null>(null)
const entries = ref<TimeEntry[]>([])
async function toggle(userId: string) {
  if (opened.value === userId) {
    opened.value = null
    return
  }
  opened.value = userId
  entries.value = []
  try {
    entries.value = await call(commands.teamEntries(userId, currentRange.value))
  } catch (err) {
    toast.error(errorMessage(err))
  }
}
const entryTime = (e: TimeEntry) => `${new Date(e.startAt).toLocaleString([], { weekday: 'short', day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' })} · ${hours((e.endAt ?? e.startAt) - e.startAt)}`

const widest = computed(() => Math.max(1, ...team.value.map((m) => m.totalMs)))

async function load() {
  if (!workspaces.inOrg) return
  loading.value = true
  try {
    if (org.members.length === 0) await org.load().catch(() => {})
    await Promise.all([org.loadPolicies().catch(() => {}), tags.load().catch(() => {}), costCenters.load().catch(() => {})])
    team.value = await call(commands.teamSummary(props.range))
  } catch (err) {
    toast.error(errorMessage(err))
  } finally {
    loading.value = false
  }
}
onMounted(load)
watch([() => props.range.from, () => props.range.to, () => workspaces.active?.id], () => {
  opened.value = null
  void load()
})

// One search for both lists: the departments' and the people's.
const { search, searching, matches: matchesDepartment } = useTableSearch<{ path: string }>([], (g) => [g.path])
const departments = ref<(string | null)[]>([])
const departmentOptions = computed<FilterOption[]>(() => departmentTotals.value.map((g) => ({ value: g.path, label: g.path })))
const clearFilters = () => {
  search.value = ''
  departments.value = []
}
const inDepartments = (userId: string) => departments.value.length === 0 || departmentsOf(userId).some((d) => passes(departments.value, d))
const shownDepartments = computed(() => departmentTotals.value.filter((g) => matchesDepartment(g) && passes(departments.value, g.path)))
const shownTeam = computed(() => {
  const words = search.value.trim().toLowerCase().split(/\s+/).filter(Boolean)
  return team.value.filter((m) => inDepartments(m.userId) && words.every((w) => (nameOf(m.userId) || '').toLowerCase().includes(w)))
})
const { sort, sorted: sortedDepartments } = useSort(shownDepartments, {
  department: (g) => g.path,
  people: (g) => g.count,
  total: (g) => g.total,
  billable: (g) => g.billable,
})
</script>

<template>

  <EmptyState v-if="!workspaces.inOrg" :icon="Users" :text="$t('team.personal')" />
  <EmptyState v-else-if="!['group', 'org'].includes(workspaces.scopeOf('entry.read') ?? '')" :icon="Users" :text="$t('noAccess.team')" />

  <template v-else>
    <div class="mb-6 grid gap-4 sm:grid-cols-3">
      <Card class="py-4"><CardHeader class="px-4"><CardDescription>{{ $t('team.total') }}</CardDescription><CardTitle class="text-2xl tabular-nums">{{ hours(total) }}</CardTitle></CardHeader></Card>
      <Card class="py-4">
        <CardHeader class="px-4">
          <CardDescription>{{ $t('team.billable') }}</CardDescription>
          <CardTitle class="text-2xl tabular-nums">
            {{ hours(billable) }}
            <span v-if="total > 0" class="text-sm font-normal text-muted-foreground">· {{ Math.round((billable / total) * 100) }} %</span>
          </CardTitle>
        </CardHeader>
      </Card>
      <Card class="py-4"><CardHeader class="px-4"><CardDescription>{{ $t('team.peopleColumn') }}</CardDescription><CardTitle class="text-2xl tabular-nums">{{ team.length }}</CardTitle></CardHeader></Card>
    </div>
    <div class="grid gap-4">
    <TableToolbar v-if="team.length" v-model="search" class="!mb-0" :active="searching || departments.length > 0" :placeholder="$t('team.search')" @clear="clearFilters">
      <MultiFilter v-if="departmentOptions.length" v-model="departments" :label="$t('team.department')" :options="departmentOptions" />
    </TableToolbar>
    <section v-if="shownDepartments.length" class="grid gap-1">
      <h2 class="text-sm font-medium">{{ $t('team.departments') }}</h2>
      <div class="overflow-x-auto rounded-lg border">
        <table class="w-full text-sm">
          <thead class="text-left text-xs text-muted-foreground">
            <tr class="border-b">
              <SortHead :sort="sort" column="department" class="px-3 py-2 font-medium">{{ $t('team.department') }}</SortHead>
              <SortHead :sort="sort" column="people" class="px-3 py-2 font-medium">{{ $t('team.peopleColumn') }}</SortHead>
              <SortHead :sort="sort" column="total" class="px-3 py-2 text-right font-medium">{{ $t('team.total') }}</SortHead>
              <SortHead :sort="sort" column="billable" class="px-3 py-2 text-right font-medium">{{ $t('team.billable') }}</SortHead>
            </tr>
          </thead>
          <tbody>
            <tr v-for="g in sortedDepartments" :key="g.path" class="border-b last:border-b-0 hover:bg-muted/30">
              <td class="px-3 py-1.5 font-medium">{{ g.path }}</td>
              <td class="whitespace-nowrap px-3 py-1.5 text-muted-foreground">{{ $t('team.people', g.count) }}</td>
              <td class="px-3 py-1.5 text-right tabular-nums">{{ hours(g.total) }}</td>
              <td class="px-3 py-1.5 text-right tabular-nums text-muted-foreground">{{ hours(g.billable) }}</td>
            </tr>
          </tbody>
        </table>
      </div>
    </section>

    <section v-if="outliers.length" class="rounded-lg border border-amber-500/40 bg-amber-500/5 p-3 text-sm">
      <h2 class="font-medium">{{ $t('team.outliers') }}</h2>
      <p class="mt-1 text-muted-foreground">
        <span v-for="(m, i) in outliers" :key="m.userId">{{ i ? ', ' : '' }}{{ nameOf(m.userId) || $t('team.someone') }} ({{ signed(overtime(m)!) }})</span>
      </p>
    </section>

    <p v-if="!loading && team.length === 0" class="py-6 text-center text-sm text-muted-foreground">{{ $t('team.empty') }}</p>
    <p v-else-if="shownTeam.length === 0" class="py-6 text-center text-sm text-muted-foreground">{{ $t('table.noMatch') }}</p>
    <ul v-else class="grid gap-3">
      <li v-for="m in shownTeam" :key="m.userId" class="rounded-lg border p-3">
        <div class="flex items-baseline gap-3">
          <span class="flex flex-1 items-center self-center font-medium"><PersonPopover :user-id="m.userId"><button type="button" class="flex items-center gap-2"><UserAvatar :user-id="m.userId" size="sm" />{{ nameOf(m.userId) || $t('team.someone') }}</button></PersonPopover></span>
          <span class="text-sm tabular-nums">{{ hours(m.totalMs) }}</span>
          <span v-if="overtime(m) !== null" class="text-xs tabular-nums" :class="outlier(m) ? 'font-medium text-amber-600' : 'text-muted-foreground'">{{ signed(overtime(m)!) }}</span>
          <span class="w-24 text-right text-xs tabular-nums text-muted-foreground">{{ $t('team.billableShort', { h: hours(m.billableMs) }) }}</span>
          <Button size="sm" variant="ghost" @click="toggle(m.userId)">{{ opened === m.userId ? $t('team.hideEntries') : $t('team.entries') }}</Button>
        </div>
        <div class="mt-2 h-1.5 rounded-full bg-muted"><div class="h-full rounded-full bg-primary" :style="{ width: `${(m.totalMs / widest) * 100}%` }" /></div>
        <ul class="mt-3 grid gap-1 text-sm">
          <li v-for="p in m.projects" :key="p.projectId ?? 'none'" class="flex items-center gap-2">
            <span class="size-2.5 rounded-full" :style="{ backgroundColor: p.projectId ? projects.byId.get(p.projectId)?.color : 'var(--muted-foreground)' }" />
            <span class="flex-1 truncate">{{ projectName(p.projectId) || $t('team.noProject') }}</span>
            <span class="tabular-nums text-muted-foreground">{{ hours(p.ms) }}</span>
          </li>
        </ul>
        <p v-if="m.tags.length" class="mt-2 text-xs text-muted-foreground">
          {{ $t('team.tags') }}: <span v-for="(t, i) in m.tags" :key="t.id">{{ i ? ', ' : '' }}{{ tagName(t.id) || '·' }} {{ hours(t.ms) }}</span>
        </p>
        <p v-if="m.costCenters.length" class="mt-1 text-xs text-muted-foreground">
          {{ $t('team.costCenters') }}: <span v-for="(c, i) in m.costCenters" :key="c.id">{{ i ? ', ' : '' }}{{ costCenterCode(c.id) || '·' }} {{ hours(c.ms) }}</span>
        </p>
        <ul v-if="opened === m.userId" class="mt-3 divide-y rounded-md border text-xs">
          <li v-for="e in entries" :key="e.id" class="flex items-center gap-3 px-2 py-1.5">
            <span class="w-52 tabular-nums text-muted-foreground">{{ entryTime(e) }}</span>
            <span class="w-32 truncate">{{ projectName(e.projectId) }}</span>
            <span class="flex-1 truncate text-muted-foreground"><EntryFieldChips :fields="e.addonFields" class="mr-2" />{{ e.note }}</span>
          </li>
          <li v-if="entries.length === 0" class="px-2 py-2 text-muted-foreground">{{ $t('team.noEntries') }}</li>
        </ul>
      </li>
    </ul>
    <p class="text-xs text-muted-foreground">{{ $t('team.hint') }}</p>
    </div>
  </template>
</template>