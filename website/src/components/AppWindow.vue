<script setup lang="ts">
// Interactive demo of the app's Dashboard screen. Website-only code.
// The timer is shared with the header and the quick switch.
import { ref, computed, nextTick, onMounted, onBeforeUnmount } from 'vue'
import AppSidebar from './AppSidebar.vue'
import QuickSwitchPanel from './QuickSwitchPanel.vue'
import DonutChart from './preview/DonutChart.vue'
import EmptyState from './preview/EmptyState.vue'
import { useDashboard, fmtHM } from '../composables/useDashboard'

const {
  state, clock, entry, toggle, stop,
  stats, breakdowns, chart, projects, budgets, costCenters, startProject,
} = useDashboard()

const chartLabel = computed(() => `Tracked per day. ${chart.value.days.map((d) => `${d.label} ${fmtHM(d.min)} of ${fmtHM(d.target)} hours`).join(', ')}`)

const isCurrent = (id: string) => !!entry.value && !!entry.value.proj && entry.value.proj.id === id
const actionLabel = (id: string, name: string) => `${isCurrent(id) ? (state.run ? 'Pause' : 'Resume') : 'Start'} timer on ${name}`

// Sidebar. Layout is pure container queries; this tracks what the toggle button does:
// collapse to the rail when there is room for the full sidebar, otherwise open it as an overlay.
const FULL = 720 // keep in step with the container queries below
const root = ref<HTMLElement | null>(null)
const side = ref<InstanceType<typeof AppSidebar> | null>(null)
const toggleButton = ref<HTMLButtonElement | null>(null)
const scroller = ref<HTMLElement | null>(null)
const full = ref(true)
const open = ref(false)
const collapsed = ref(false)
async function toggleSide() {
  if (full.value) {
    collapsed.value = !collapsed.value
    return
  }
  open.value = true
  await nextTick()
  side.value?.focus()
}
async function closeSide() {
  if (!open.value) return
  open.value = false
  await nextTick()
  toggleButton.value?.focus()
}
function home() {
  closeSide()
  scroller.value?.scrollTo({ top: 0 })
}
let observer: ResizeObserver | null = null
onMounted(() => {
  observer = new ResizeObserver(([e]) => {
    full.value = e.contentRect.width >= FULL
    if (full.value) open.value = false
  })
  if (root.value) observer.observe(root.value)
})
onBeforeUnmount(() => observer?.disconnect())

// Quick switch, opened from the timer pill.
const quick = ref(false)
const quickDialog = ref<HTMLElement | null>(null)
const pillButton = ref<HTMLButtonElement | null>(null)
async function openQuick() {
  quick.value = true
  await nextTick()
  quickDialog.value?.querySelector('input')?.focus()
}
async function closeQuick() {
  if (!quick.value) return
  quick.value = false
  await nextTick()
  pillButton.value?.focus({ preventScroll: true })
}
function escape() {
  if (quick.value) closeQuick()
  else closeSide()
}

const PAUSE = 'M15 3h3a1 1 0 0 1 1 1v16a1 1 0 0 1-1 1h-3a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1zM6 3h3a1 1 0 0 1 1 1v16a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1z'
const PLAY = 'M6 3l14 9-14 9z'
</script>

<template>
  <div ref="root" class="zt app" :class="{ 'app--open': open, 'app--collapsed': collapsed }" role="region" aria-label="Zeima dashboard preview" @keydown.esc="escape">
    <div id="app-preview-side" class="app__side" :inert="quick">
      <AppSidebar ref="side" @close="closeSide" @home="home" />
    </div>
    <div v-if="open" class="app__scrim" aria-hidden="true" @click="closeSide"></div>

    <div ref="scroller" class="app__content" tabindex="0" role="group" aria-label="Dashboard" :inert="open || quick">
      <div class="app__bar">
        <button ref="toggleButton" type="button" class="app__ib app__toggle" aria-label="Toggle sidebar" aria-controls="app-preview-side" :aria-expanded="full ? !collapsed : open" @click="toggleSide">
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2zM9 3v18" /></svg>
        </button>
        <span class="app__sep" aria-hidden="true"></span>
        <span class="app__title">Dashboard</span>

        <div role="group" aria-label="Timer" class="app__pill">
          <button ref="pillButton" type="button" class="app__pill-info" title="Quick switch" aria-haspopup="dialog" @click="openQuick">
            <template v-if="!entry">
              <svg class="mut" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M15.914 4a1.5 1.5 0 00-2.474-1.561l-9 9A1.5 1.5 0 005.5 14h4.002a.5.5 0 01.471.666L8.086 20a1.5 1.5 0 002.475 1.56l9-9A1.5 1.5 0 0018.5 10h-3.997a.5.5 0 01-.472-.667z" /></svg>
              <span class="mut">Not tracking</span>
            </template>
            <template v-else>
              <span v-if="!state.run" style="color:var(--warn)">Paused</span>
              <span class="square" :style="{ background: entry.act.color }"></span>
              <span class="app__pill-name">{{ entry.act.name }}</span>
              <template v-if="state.run">
                <span v-if="entry.proj" class="app__pill-proj"><span class="dot" :style="{ background: entry.proj.color }"></span>{{ entry.proj.name }}</span>
                <span class="z-mono num app__clock">{{ clock }}</span>
              </template>
            </template>
          </button>
          <template v-if="entry">
            <button type="button" class="app__ib" :aria-label="state.run ? 'Pause' : 'Resume'" @click="toggle">
              <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path :d="state.run ? PAUSE : PLAY" /></svg>
            </button>
            <button type="button" class="app__ib" aria-label="Stop" @click="stop">
              <svg width="14" height="14" viewBox="0 0 24 24" fill="currentColor" stroke="currentColor" stroke-width="2" stroke-linejoin="round" aria-hidden="true"><path d="M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z" /></svg>
            </button>
          </template>
        </div>
      </div>

      <div class="app__main">
        <div class="grid grid--3">
          <section v-for="s in stats" :key="s.label" class="card stat">
            <span class="mut">{{ s.label }}</span>
            <span class="stat__value num" :style="{ color: s.warn ? 'var(--warn)' : 'var(--foreground)' }">{{ s.value }}</span>
            <span class="mut stat__note">{{ s.note }}</span>
          </section>
        </div>

        <div class="grid grid--3">
          <section v-for="b in breakdowns" :key="b.title" class="card">
            <div class="card__head"><h3>{{ b.title }}</h3><span class="mut num small">{{ fmtHM(b.total) }} h</span></div>
            <EmptyState v-if="!b.slices.length" icon="clock" text="Nothing tracked yet." />
            <DonutChart v-else :slices="b.slices" :label="`${b.title} this week`" />
          </section>
        </div>

        <div class="grid grid--2">
          <section class="card">
            <div class="card__head"><h3>Tracked per day</h3></div>
            <div class="chart" role="img" :aria-label="chartLabel">
              <div class="chart__plot">
                <span v-for="n in chart.hours + 1" :key="n" class="chart__line" :style="{ bottom: ((n - 1) / chart.hours) * 100 + '%' }"></span>
                <div v-for="(d, i) in chart.days" :key="d.iso" class="chart__day">
                  <span class="chart__bar" :style="{ height: d.h + '%' }"></span>
                  <span class="chart__bar chart__bar--target" :style="{ height: d.t + '%' }"></span>
                  <div class="tip" :class="i < 4 ? 'tip--right' : 'tip--left'">
                    <strong>{{ d.label }}</strong>
                    <span><i style="background:var(--chart-2)"></i><em>Hours</em><b class="z-mono">{{ fmtHM(d.min) }} h</b></span>
                    <span><i style="background:var(--muted-foreground)"></i><em>Target</em><b class="z-mono">{{ fmtHM(d.target) }} h</b></span>
                  </div>
                </div>
              </div>
              <div class="chart__labels"><span v-for="d in chart.days" :key="d.iso">{{ d.label }}</span></div>
            </div>
          </section>

          <section class="card">
            <div class="card__head"><h3>Projects this week</h3></div>
            <EmptyState v-if="!projects.length" icon="clock" text="Nothing tracked yet." />
            <ul v-else class="rows">
              <li v-for="p in projects" :key="p.id ?? 'none'">
                <component :is="p.id ? 'button' : 'div'" class="row" :type="p.id ? 'button' : undefined" :title="p.id ? actionLabel(p.id, p.name) : undefined" @click="p.id && startProject(p.id)">
                  <span class="row__line">
                    <span class="row__name"><span class="dot" :class="{ 'dot--none': !p.id }" :style="p.id ? { background: p.color } : undefined"></span><span class="ell">{{ p.name }}</span></span>
                    <span class="mut num">{{ fmtHM(p.min) }} h</span>
                  </span>
                  <span class="track"><span :style="{ width: p.bar + '%', background: p.color }"></span></span>
                  <span v-if="p.id" class="sr">{{ actionLabel(p.id, p.name) }}</span>
                </component>
              </li>
            </ul>
          </section>

          <section class="card">
            <div class="card__head"><h3>Project budgets</h3></div>
            <EmptyState v-if="!budgets.length" icon="target" text="No project has a budget." />
            <ul v-else class="rows">
              <li v-for="b in budgets" :key="b.id">
                <button type="button" class="row" :title="actionLabel(b.id, b.name)" @click="startProject(b.id)">
                  <span class="row__line">
                    <span class="row__name"><span class="dot" :style="{ background: b.color }"></span><span class="ell">{{ b.name }}</span></span>
                    <span class="mut num">{{ fmtHM(b.used) }} / {{ fmtHM(b.total) }} h · Total</span>
                  </span>
                  <span class="track"><span :class="`fill--${b.tone}`" :style="{ width: Math.min(100, b.pct) + '%' }"></span></span>
                  <span class="sr">{{ actionLabel(b.id, b.name) }}</span>
                </button>
              </li>
            </ul>
          </section>

          <section class="card">
            <div class="card__head"><h3>Cost centers this month</h3></div>
            <EmptyState v-if="!costCenters.length" icon="bank" text="Nothing tracked yet." />
            <ul v-else class="rows">
              <li v-for="c in costCenters" :key="c.key">
                <div class="row">
                  <span class="row__line"><span class="ell">{{ c.label }}</span><span class="mut num">{{ fmtHM(c.min) }} h · {{ c.share }} %</span></span>
                  <span class="track"><span class="fill--ok" :style="{ width: c.share + '%' }"></span></span>
                </div>
              </li>
            </ul>
          </section>
        </div>
      </div>
    </div>

    <div v-if="quick" class="quick">
      <div class="quick__scrim" aria-hidden="true" @click="closeQuick"></div>
      <div ref="quickDialog" class="quick__dialog" role="dialog" aria-modal="true" aria-label="Quick switch">
        <QuickSwitchPanel embedded @done="closeQuick" />
      </div>
    </div>
  </div>
</template>

<style scoped>
.app { container: app / inline-size; position: relative; display: flex; height: clamp(520px, 80vh, 680px); overflow: hidden; background: var(--background); color: var(--foreground); font-size: 13px; line-height: 18px; text-align: left; }
.app__side { flex: none; width: clamp(196px, 25cqw, 220px); height: 100%; min-height: 0; font-size: 13px; }
.app__scrim { position: absolute; inset: 0; z-index: 2; background: rgb(0 0 0 / 0.5); }
.app__content { container: content / inline-size; flex: 1 1 0; min-width: 0; height: 100%; overflow: hidden auto; }
.app__content:focus-visible { outline: 3px solid #60a5fa; outline-offset: -3px; }
.app__bar { position: sticky; top: 0; z-index: 1; background: var(--background); height: 48px; display: flex; align-items: center; gap: 8px; padding: 0 12px; border-bottom: 1px solid var(--border); }
.app__sep { flex: none; width: 1px; height: 16px; margin-right: 6px; background: var(--border); }
.app__title { font-size: 14px; font-weight: 500; }
.app__pill { margin-left: auto; min-width: 0; display: flex; align-items: center; gap: 2px; border: 1px solid var(--border); border-radius: 999px; padding: 2px; }
.app__pill-info { height: 26px; display: flex; align-items: center; gap: 6px; padding: 0 10px; min-width: 0; white-space: nowrap; }
button.app__pill-info { border: 0; border-radius: 999px; background: transparent; color: var(--foreground); font: inherit; cursor: pointer; }
button.app__pill-info:hover { background: var(--accent); }
.app__pill-name { overflow: hidden; text-overflow: ellipsis; min-width: 0; }
.app__pill-proj { display: flex; align-items: center; gap: 6px; color: var(--muted-foreground); }
.app__clock { margin-left: 4px; }
.app__ib { width: 26px; height: 26px; flex: none; border: 0; border-radius: 999px; background: transparent; color: var(--foreground); display: flex; align-items: center; justify-content: center; cursor: pointer; }
.app__ib:hover { background: var(--accent); }
.app__toggle { border-radius: 8px; }

/* Cards: one column, then two, then the three of the app, by the width left beside the sidebar. */
.app__main { display: flex; flex-direction: column; gap: var(--gap); padding: var(--gap); --gap: clamp(10px, 2.2cqw, 16px); --pad: clamp(12px, 2.6cqw, 24px); }
.grid { display: grid; grid-template-columns: minmax(0, 1fr); gap: var(--gap); }
.card { display: flex; flex-direction: column; gap: var(--pad); min-width: 0; padding: var(--pad); background: var(--card); border: 1px solid var(--border); border-radius: 12px; box-shadow: 0 1px 2px rgb(0 0 0 / 0.05); }
.card__head { display: flex; align-items: baseline; justify-content: space-between; gap: 8px; }
.card h3 { margin: 0; font-size: 14px; line-height: 16px; font-weight: 600; }
.stat { gap: 6px; }
.stat__value { font-size: clamp(22px, 5cqw, 30px); line-height: 1.2; font-weight: 600; }
.stat__note { margin-top: clamp(2px, 1.4cqw, 12px); }
.mut { color: var(--muted-foreground); }
.small { font-size: 11px; }
.num { font-variant-numeric: tabular-nums; white-space: nowrap; }
.dot { width: 10px; height: 10px; border-radius: 999px; flex: none; }
.dot--none { border: 1px dashed var(--muted-foreground); }
.square { width: 10px; height: 10px; border-radius: 3px; flex: none; }
.ell { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; min-width: 0; }
.sr { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }

.chart { flex: 1; display: flex; flex-direction: column; min-height: 200px; }
.chart__plot { position: relative; flex: 1; display: flex; }
.chart__line { position: absolute; left: 0; right: 0; height: 1px; background: var(--border); opacity: .6; }
.chart__day { position: relative; flex: 1 1 0; min-width: 0; display: flex; align-items: flex-end; justify-content: center; gap: 2px; padding: 0 3px; }
.chart__bar { flex: 0 1 20px; min-width: 0; min-height: 2px; background: var(--chart-2); border-radius: 3px 3px 0 0; transition: height .3s ease; }
.chart__bar--target { background: var(--muted-foreground); }
.chart__day:hover { z-index: 1; background: linear-gradient(var(--border), var(--border)) center / 1px 100% no-repeat; }
.tip { display: none; position: absolute; top: 8px; min-width: 128px; flex-direction: column; gap: 6px; padding: 6px 10px; border: 1px solid var(--border); border-radius: 10px; background: var(--background); box-shadow: 0 10px 25px -5px rgb(0 0 0 / 0.2); font-size: 11px; line-height: 14px; white-space: nowrap; pointer-events: none; }
.tip--right { left: 60%; }
.tip--left { right: 60%; }
.tip span { display: flex; align-items: center; gap: 8px; }
.tip i { width: 10px; height: 10px; border-radius: 2px; }
.tip em { flex: 1; font-style: normal; color: var(--muted-foreground); }
.tip b { font-weight: 500; }
.chart__day:hover .tip { display: flex; }
.quick { position: absolute; inset: 0; z-index: 4; display: flex; align-items: center; justify-content: center; }
.quick__scrim { position: absolute; inset: 0; background: rgb(0 0 0 / 0.5); }
.quick__dialog { position: relative; width: min(520px, calc(100% - 24px)); height: min(384px, calc(100% - 24px)); }
.chart__labels { display: flex; margin-top: 10px; }
.chart__labels span { flex: 1 1 0; min-width: 0; text-align: center; font-size: 11px; line-height: 16px; font-weight: 500; color: var(--muted-foreground); }

.rows { display: flex; flex-direction: column; gap: 6px; margin: -4px 0; padding: 0; list-style: none; }
.row { position: relative; display: flex; flex-direction: column; gap: 4px; width: calc(100% + 12px); margin: 0 -6px; padding: 4px 6px; border: 0; border-radius: 6px; background: transparent; color: var(--foreground); font: inherit; text-align: left; }
button.row { cursor: pointer; }
button.row:hover { background: var(--accent); }
button.row:hover .track { background: var(--background); }
.row__line { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; column-gap: 8px; }
.row__line > .num { margin-left: auto; }
.row__name { display: flex; align-items: center; gap: 8px; min-width: 0; }
.track { display: block; height: 6px; border-radius: 999px; background: var(--muted); overflow: hidden; }
.track span { display: block; height: 100%; border-radius: 999px; }
.fill--ok { background: color-mix(in srgb, var(--primary) 70%, transparent); }
.fill--warn { background: #fd9a00; }
.fill--over { background: #fb2c36; }

@container content (min-width: 340px) {
  .grid--3, .grid--2 { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .grid--3 > :last-child { grid-column: 1 / -1; }
}
@container content (min-width: 340px) and (max-width: 479.98px) {
  .grid--2 { grid-template-columns: minmax(0, 1fr); }
}
@container content (min-width: 480px) {
  .grid--3 { grid-template-columns: repeat(3, minmax(0, 1fr)); }
  .grid--3 > :last-child { grid-column: auto; }
}

/* Icon rail, when the sidebar was collapsed by hand. */
@container app (min-width: 720px) {
  .app--collapsed .app__side { width: 53px; }
  .app--collapsed .app__side :deep(.side__text) { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
  .app--collapsed .app__side :deep(.side__item) { justify-content: center; padding: 0; }
}
/* Icon rail for lack of room; the toggle opens the full sidebar as an overlay. */
@container app (max-width: 719.98px) {
  .app__side { width: 53px; }
  .app__side :deep(.side__text) { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); white-space: nowrap; }
  .app__side :deep(.side__item) { justify-content: center; padding: 0; }
  .app__side :deep(.side__list) { scrollbar-width: none; }
  .app--open .app__side { position: absolute; inset: 0 auto 0 0; z-index: 3; width: min(240px, 85cqw); box-shadow: 0 0 32px rgb(0 0 0 / 0.25); animation: side-in .2s ease; }
  .app--open .app__content { margin-left: 53px; }
  .app--open .app__side :deep(.side__text) { position: static; width: auto; height: auto; clip-path: none; }
  .app--open .app__side :deep(.side__chev--brand) { display: none; }
  .app--open .app__side :deep(.side__item) { justify-content: flex-start; padding: 0 8px; }
  .app--open .app__side :deep(.side__close) { display: flex; }
}
/* No room for the rail: the sidebar only exists as the drawer. */
@container app (max-width: 519.98px) {
  .app__side { display: none; }
  .app--open .app__side { display: block; }
  .app--open .app__content { margin-left: 0; }
}
/* The top bar follows the width beside the sidebar. */
@container content (max-width: 499.98px) {
  .app__pill-proj { display: none; }
}
@container content (max-width: 379.98px) {
  .app__bar { gap: 6px; padding: 0 8px; }
  .app__sep { margin-right: 2px; }
  .app__pill-name { display: none; }
  .app__pill-info { padding: 0 8px; }
}
@keyframes side-in { from { transform: translateX(-100%); } to { transform: none; } }
</style>
