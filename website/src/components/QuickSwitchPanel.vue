<script setup lang="ts">
// Working quick switch panel. Same structure as the app's QuickSwitchPanel; shares its timer with the app window and the header.
import { ref, computed } from 'vue'
import { useTimer, type Activity, type Project, type Tag } from '../composables/useTimer'

type TokenKind = 'project' | 'tag'
interface Token {
  kind: TokenKind
  term: string
  start: number
  end: number
}
interface Parsed {
  tokens: Token[]
  /** The @ or # word still being typed at the end of the input. */
  active: Token | null
  text: string
}
type Option =
  | { kind: 'recent'; key: string; a: Activity; p: Project | null; t: Tag[] }
  | { kind: 'activity'; key: string; a: Activity }
  | { kind: 'create'; key: string; name: string }
  | { kind: 'project'; key: string; p: Project }
  | { kind: 'tag'; key: string; t: Tag }
interface Section {
  title: string
  options: Option[]
}
interface Row {
  o: Option
  i: number
  icon: string
  dotRadius: string
  dot: string
  name: string
  sub: string
  subDot: string
  tags: Tag[]
  right: string
}
interface Picks {
  project: Project | null
  tags: Tag[]
}

// embedded: shown as a dialog inside the dashboard preview, which closes once something is done.
const props = defineProps<{ embedded?: boolean }>()
const emit = defineEmits<{ done: [] }>()

const { state, clock, start, startNew, toggle, stop, edit } = useTimer()

const query = ref('')
const sel = ref(0)
const pickProject = ref<Project | null>(null)
const pickTags = ref<Tag[]>([])

const HIST = 'M3 12a9 9 0 1 0 3-6.7L3 8M3 3v5h5M12 7v5l4 2'
const PLAY = 'M6 3l14 9-14 9z'
const PLUS = 'M5 12h14M12 5v14'
const TAG = 'M12.586 2.586A2 2 0 0 0 11.172 2H4a2 2 0 0 0-2 2v7.172a2 2 0 0 0 .586 1.414l8.704 8.704a2.426 2.426 0 0 0 3.42 0l6.58-6.58a2.426 2.426 0 0 0 0-3.42zM7.5 7.5h.01'
const FOLDER = 'M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2z'

function parse(input: string): Parsed {
  const tokens: Token[] = []; const words: string[] = []; let active: Token | null = null; const re = /\S+/g; let m: RegExpExecArray | null
  while ((m = re.exec(input))) {
    const w = m[0]; const start = m.index; const end = start + w.length
    const kind = w[0] === '@' ? 'project' : w[0] === '#' ? 'tag' : null
    if (kind && end === input.length) active = { kind, term: w.slice(1), start, end }
    else if (kind && w.length > 1) tokens.push({ kind, term: w.slice(1), start, end })
    else words.push(w)
  }
  return { tokens, active, text: words.join(' ') }
}
function removeTokens(input: string, toks: Token[]) {
  let out = input
  toks.slice().sort((a, b) => b.start - a.start).forEach((t) => { out = out.slice(0, t.start) + out.slice(t.end) })
  const trimmed = out.replace(/\s+/g, ' ').replace(/^\s+/, '')
  return trimmed.trim() ? trimmed.replace(/\s*$/, ' ') : ''
}
function rank<T>(items: T[], q: string, keys: (item: T) => string[]) {
  const s = (q || '').trim().toLowerCase()
  if (!s) return items
  const score = (it: T) => {
    let best = 9
    keys(it).forEach((k) => {
      const v = String(k).toLowerCase()
      if (v === s) best = Math.min(best, 0)
      else if (v.indexOf(s) === 0) best = Math.min(best, 1)
      else if (v.indexOf(s) > -1) best = Math.min(best, 2)
    })
    return best
  }
  return items.filter((it) => score(it) < 9).sort((a, b) => score(a) - score(b))
}
const usableTags = (projectId: string | null) => state.tags.filter((t) => !t.projectId || t.projectId === projectId)

const chips = computed<Picks>(() => (state.run ? { project: state.run.proj, tags: state.run.tags } : { project: pickProject.value, tags: pickTags.value }))

function setPicks(project: Project | null, tags: Tag[], extra?: { query?: string; sel?: number }) {
  const pid = project ? project.id : null
  const kept = tags.filter((t) => !t.projectId || t.projectId === pid)
  if (state.run) edit({ proj: project, tags: kept })
  else { pickProject.value = project; pickTags.value = kept }
  if (extra) { if (extra.query !== undefined) query.value = extra.query; if (extra.sel !== undefined) sel.value = extra.sel }
}

function onInput(e: Event) {
  const value = (e.target as HTMLInputElement).value
  const parsed = parse(value)
  const c = chips.value
  let project = c.project; const tags = c.tags.slice(); const done: Token[] = []
  parsed.tokens.forEach((t) => {
    const term = t.term.toLowerCase()
    if (t.kind === 'project') {
      const p = state.projects.find((x) => (x.alias || '').toLowerCase() === term) || state.projects.find((x) => x.name.toLowerCase().indexOf(term) === 0)
      if (p) { project = p; done.push(t) }
    } else {
      const g = usableTags(project ? project.id : null).find((x) => x.name.toLowerCase().indexOf(term) === 0)
      if (g) { if (!tags.some((x) => x.id === g.id)) tags.push(g); done.push(t) }
    }
  })
  const next = done.length ? removeTokens(value, done) : value
  if (done.length) setPicks(project, tags, { query: next, sel: 0 })
  else { query.value = next; sel.value = 0 }
}

const opts = computed(() => {
  const run = state.run
  const c = chips.value
  const parsed = parse(query.value)
  const mode = parsed.active ? parsed.active.kind : 'activity'
  const term = parsed.active ? parsed.active.term : parsed.text
  const sections: Section[] = []
  if (mode === 'project') {
    sections.push({ title: 'Projects', options: rank(state.projects, term, (p) => [p.alias, p.name]).map((p): Option => ({ kind: 'project', key: p.id, p })) })
  } else if (mode === 'tag') {
    const list = rank(usableTags(c.project ? c.project.id : null).filter((t) => !c.tags.some((x) => x.id === t.id)), term, (t) => [t.name])
    sections.push({ title: 'Tags', options: list.map((t): Option => ({ kind: 'tag', key: t.id, t })) })
  } else if (!run) {
    const picked = !!c.project || c.tags.length > 0
    if (!picked) {
      const rec = state.recent.map((r, i) => ({ kind: 'recent' as const, key: 'recent' + i, a: r.act, p: r.proj, t: r.tags }))
        .filter((r) => !term.trim() || r.a.name.toLowerCase().indexOf(term.trim().toLowerCase()) > -1)
      if (rec.length) sections.push({ title: 'Recent', options: rec })
    }
    const acts = rank(state.acts, term, (a) => [a.name]).map((a): Option => ({ kind: 'activity', key: a.id, a }))
    if (term.trim() && !state.acts.some((a) => a.name.toLowerCase() === term.trim().toLowerCase())) acts.push({ kind: 'create', key: 'create', name: term.trim() })
    sections.push({ title: 'Activities', options: acts })
  }
  const filtered = sections.filter((s) => s.options.length)
  return { mode, term, parsed, sections: filtered, flat: filtered.reduce<Option[]>((acc, s) => acc.concat(s.options), []) }
})

const selIdx = computed(() => Math.min(sel.value, Math.max(0, opts.value.flat.length - 1)))
const picked = computed(() => !!chips.value.project || chips.value.tags.length > 0)

const rows = computed(() => {
  let idx = -1
  return opts.value.sections.map((sec) => ({
    title: sec.title,
    rows: sec.options.map((o) => {
      idx += 1
      const row: Row = { o, i: idx, icon: PLAY, dotRadius: '999px', dot: '', name: '', sub: '', subDot: '', tags: [], right: '' }
      const fill = (patch: Partial<Row>) => Object.assign(row, patch)
      if (o.kind === 'recent') fill({ icon: HIST, dotRadius: '2px', dot: o.a.color, name: o.a.name, sub: o.p ? o.p.alias : '', subDot: o.p ? o.p.color : '', tags: o.t })
      else if (o.kind === 'activity') fill({ icon: PLAY, dotRadius: '2px', dot: o.a.color, name: o.a.name, right: picked.value ? 'with project/tags above' : '' })
      else if (o.kind === 'create') fill({ icon: PLUS, name: 'Create activity "' + o.name + '"', right: 'and start' })
      else if (o.kind === 'project') fill({ icon: FOLDER, dot: o.p.color, name: o.p.name, right: o.p.alias })
      else fill({ icon: TAG, tags: [o.t] })
      return row
    }),
  }))
})

function resetPicks() { pickProject.value = null; pickTags.value = [] }
function choose(opt: Option | undefined) {
  if (!opt) return
  const c = chips.value
  const parsed = parse(query.value)
  const dropActive = () => (parsed.active ? removeTokens(query.value, [parsed.active]) : query.value)
  const begin = (a: Activity, p: Project | null, t: Tag[]) => { start(a, p, t); query.value = ''; sel.value = 0; resetPicks(); emit('done') }
  if (opt.kind === 'recent') begin(opt.a, opt.p, opt.t)
  else if (opt.kind === 'activity') begin(opt.a, c.project, c.tags)
  else if (opt.kind === 'create') { startNew(opt.name, c.project, c.tags); query.value = ''; sel.value = 0; resetPicks(); emit('done') }
  else if (opt.kind === 'project') setPicks(opt.p, c.tags, { query: dropActive(), sel: 0 })
  else if (opt.kind === 'tag') setPicks(c.project, c.tags.concat([opt.t]), { query: dropActive(), sel: 0 })
}

function onKey(e: KeyboardEvent) {
  const o = opts.value
  const n = o.flat.length; const k = e.key
  if (k === 'ArrowDown') { e.preventDefault(); sel.value = n ? (selIdx.value + 1) % n : 0 }
  else if (k === 'ArrowUp') { e.preventDefault(); sel.value = n ? (selIdx.value - 1 + n) % n : 0 }
  else if (k === 'Enter' || (k === 'Tab' && o.mode !== 'activity')) {
    if (state.run && o.mode === 'activity') { e.preventDefault(); edit({ note: query.value.trim() }); emit('done') }
    else if (n) { e.preventDefault(); choose(o.flat[selIdx.value]) }
  } else if (k === 'Backspace' && !state.run && query.value === '' && (pickTags.value.length || pickProject.value)) {
    e.preventDefault()
    if (pickTags.value.length) pickTags.value = pickTags.value.slice(0, -1)
    else pickProject.value = null
  } else if (k === 'Escape' && !props.embedded) { e.preventDefault(); query.value = ''; sel.value = 0 }
}

const startable = computed(() => { const f = opts.value.flat[selIdx.value]; return !!f && ['activity', 'recent', 'create'].includes(f.kind) })
const placeholder = computed(() => (state.run ? 'Note …' : picked.value ? 'Search activity …' : 'Search activity … @project #tag'))
const hint = computed(() => (opts.value.mode !== 'activity' ? '↑↓ select · Enter/Tab pick · Esc close' : state.run ? 'Enter save · @ project · # tag · Esc discard' : 'Enter start · @ project · # tag · Esc close'))
const showHelp = computed(() => !!state.run && opts.value.mode === 'activity')
const showEmpty = computed(() => opts.value.flat.length === 0 && !showHelp.value)
function onToggle() { toggle(); query.value = '' }
function onStop() { stop(); query.value = '' }
</script>

<template>
  <div :class="{ 'qs-host': embedded }">
    <div class="zd qs" :class="{ 'qs--embedded': embedded }">
      <div class="qs__top">
        <div style="display:flex;flex-wrap:wrap;align-items:center;gap:6px;flex:1;min-width:0">
          <template v-if="state.run">
            <span class="z-pulse" style="width:8px;height:8px;border-radius:999px;background:#22c55e;flex:none"></span>
            <span style="display:inline-flex;align-items:center;gap:8px;font-weight:500"><span :style="{ background: state.run.act.color }" style="width:10px;height:10px;border-radius:2px"></span>{{ state.run.act.name }}</span>
          </template>
          <svg v-else width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="var(--muted-foreground)" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" style="flex:none"><path d="m21 21-4.34-4.34M11 19a8 8 0 1 0 0-16 8 8 0 0 0 0 16z" /></svg>

          <span v-if="chips.project" class="chip" style="padding:2px 4px 2px 8px"><span :style="{ background: chips.project.color }" style="width:10px;height:10px;border-radius:999px"></span>{{ chips.project.name }}<button type="button" class="chip__x" aria-label="Remove project" @click="setPicks(null, chips.tags)"><svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M18 6 6 18M6 6l12 12" /></svg></button></span>
          <span v-for="tg in chips.tags" :key="tg.id" class="chip" style="gap:2px;padding:2px 4px"><span :style="{ background: tg.color }" style="border-radius:999px;padding:1px 8px;font-size:11px;line-height:16px;color:#fff">{{ tg.name }}</span><button type="button" class="chip__x" aria-label="Remove tag" @click="setPicks(chips.project, chips.tags.filter((x) => x.id !== tg.id))"><svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><path d="M18 6 6 18M6 6l12 12" /></svg></button></span>

          <input type="text" :value="query" :placeholder="placeholder" :aria-label="state.run ? 'Note' : 'Search activities'" autocomplete="off" spellcheck="false" class="qs__input" @input="onInput" @keydown="onKey">
        </div>
        <div style="display:flex;align-items:center;gap:4px;flex:none">
          <template v-if="state.run">
            <span class="z-mono" style="margin-right:4px;font-size:14px;font-variant-numeric:tabular-nums">{{ clock }}</span>
            <button type="button" class="qs__btn" aria-label="Pause" @click="onToggle"><svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M14 4h4v16h-4zM6 4h4v16H6z" /></svg></button>
            <button type="button" class="qs__btn" aria-label="Stop" @click="onStop"><svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor" stroke="currentColor" stroke-width="2" stroke-linejoin="round" aria-hidden="true"><path d="M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z" /></svg></button>
          </template>
          <button v-else type="button" class="qs__btn qs__btn--primary" aria-label="Start" :style="{ opacity: startable ? 1 : 0.4 }" @click="startable && choose(opts.flat[selIdx])"><svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor" stroke="currentColor" stroke-width="2" stroke-linejoin="round" aria-hidden="true"><path d="M6 3l14 9-14 9z" /></svg></button>
        </div>
      </div>

      <div v-if="state.paused && !state.run" style="display:flex;align-items:center;gap:8px;min-height:40px;padding:4px 12px;border-bottom:1px solid var(--border)">
        <span style="width:8px;height:8px;border-radius:999px;background:#f59e0b;flex:none"></span>
        <span style="color:var(--warn)">Paused</span>
        <span style="display:inline-flex;align-items:center;gap:8px;min-width:0"><span :style="{ background: state.paused.act.color }" style="width:10px;height:10px;border-radius:2px"></span>{{ state.paused.act.name }}</span>
        <span style="margin-left:auto;display:flex;gap:4px">
          <button type="button" class="qs__btn" aria-label="Resume" @click="onToggle"><svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round" aria-hidden="true"><path d="M6 3l14 9-14 9z" /></svg></button>
          <button type="button" class="qs__btn" aria-label="Stop" @click="onStop"><svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor" stroke="currentColor" stroke-width="2" stroke-linejoin="round" aria-hidden="true"><path d="M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z" /></svg></button>
        </span>
      </div>

      <div role="listbox" aria-label="Options" class="qs__list">
        <p v-if="showHelp" style="margin:0;padding:12px;color:var(--muted-foreground)">Edit the note above. Type @ to change the project or # to add a tag. To track something else, pause or stop first.</p>
        <p v-if="showEmpty" style="margin:0;padding:12px;color:var(--muted-foreground)">Nothing found.</p>
        <div v-for="sec in rows" :key="sec.title">
          <div style="padding:8px 12px 4px;font-size:12px;line-height:16px;font-weight:500;color:var(--muted-foreground)">{{ sec.title }}</div>
          <div v-for="r in sec.rows" :key="r.o.key" role="option" :aria-selected="r.i === selIdx" class="qs__row" :style="{ background: r.i === selIdx ? 'var(--accent)' : 'transparent' }" @click="choose(r.o)" @mouseenter="sel = r.i">
            <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="var(--muted-foreground)" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" style="flex:none"><path :d="r.icon" /></svg>
            <span style="display:flex;align-items:center;gap:8px;min-width:0"><span v-if="r.dot" :style="{ borderRadius: r.dotRadius, background: r.dot }" style="width:10px;height:10px;flex:none"></span>{{ r.name }}</span>
            <span v-if="r.sub" style="display:inline-flex;align-items:center;gap:6px;color:var(--muted-foreground);min-width:0;white-space:nowrap"><span :style="{ background: r.subDot }" style="width:10px;height:10px;border-radius:999px;flex:none"></span>{{ r.sub }}</span>
            <span v-for="t in r.tags" :key="t.id" :style="{ background: t.color }" style="border-radius:999px;padding:1px 8px;font-size:11px;line-height:16px;color:#fff">{{ t.name }}</span>
            <span style="margin-left:auto;font-size:12px;line-height:16px;color:var(--muted-foreground);white-space:nowrap">{{ r.right }}</span>
          </div>
        </div>
      </div>

      <div style="display:flex;align-items:center;justify-content:flex-end;padding:6px 12px;border-top:1px solid var(--border);font-size:12px;line-height:16px;color:var(--muted-foreground)">{{ hint }}</div>
    </div>

    <div v-if="!embedded" style="min-height:56px;margin-top:20px;display:flex;align-items:flex-start" aria-live="polite">
      <span v-if="!state.run" style="font-size:15px;line-height:24px;color:var(--mut)">Click the box, type <kbd class="z-mono" style="font-size:13px;border:1px solid var(--bd);border-radius:6px;padding:1px 8px;background:var(--card);color:var(--fg)">dev @atl</kbd> and press Enter twice. The dashboard and the header follow.</span>
      <span v-else style="font-size:15px;line-height:24px;color:var(--mut)">Something is already tracking, so this box edits it, as in the app. Type <b style="color:var(--fg)">@</b> or <b style="color:var(--fg)">#</b> to change project or tags, or stop it first to start something else.</span>
    </div>
  </div>
</template>

<style scoped>
.qs { background: var(--card); color: var(--foreground); border: 1px solid var(--border); border-radius: 24px; box-shadow: 0 40px 80px -30px rgba(15,23,42,.4); overflow: hidden; display: flex; flex-direction: column; font-size: 14px; line-height: 20px; }
.qs__top { display: flex; align-items: center; gap: 8px; padding: 6px 12px; border-bottom: 1px solid var(--border); }
.qs__input { flex: 1; min-width: 128px; height: 36px; border: 0; outline: none !important; background: transparent; color: var(--foreground); font: inherit; font-size: 16px; }
.qs__btn { width: 32px; height: 32px; border: 1px solid var(--border); border-radius: 8px; background: transparent; color: var(--foreground); display: flex; align-items: center; justify-content: center; cursor: pointer; }
.qs__btn--primary { border: 0; background: var(--primary); color: var(--background); }
.qs__row { display: flex; align-items: center; gap: 12px; padding: 8px 12px; border-radius: 6px; cursor: pointer; }
.chip { display: inline-flex; align-items: center; gap: 4px; border: 1px solid var(--border); background: var(--muted); border-radius: 6px; font-size: 12px; line-height: 16px; }
.chip__x { width: 16px; height: 16px; border: 0; padding: 0; background: transparent; color: var(--muted-foreground); display: flex; align-items: center; justify-content: center; cursor: pointer; }
.qs:focus-within { border-color: var(--blue); }
.qs__list { min-height: 300px; padding: 4px; }
.qs-host, .qs--embedded { height: 100%; min-height: 0; }
.qs--embedded { border-radius: 10px; background: var(--background); }
.qs--embedded .qs__list { flex: 1; min-height: 0; overflow: auto; }
</style>
