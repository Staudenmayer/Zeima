// The documentation pages. Most are rendered straight from the repository's docs/ folder, so they have one source.
import addons from '../../../docs/addons.md?raw'
import admin from '../../../docs/admin-guide.md?raw'
import adr1 from '../../../docs/adr/0001-local-first-sqlite-rust-owned-db.md?raw'
import adr2 from '../../../docs/adr/0002-fastify-openapi-keycloak-server.md?raw'
import adr3 from '../../../docs/adr/0003-addons-extism-json-contract.md?raw'
import airgap from '../../../docs/airgap.md?raw'
import countries from '../../../docs/country-profiles.md?raw'
import helm from '../../../docs/helm.md?raw'
import keycloak from '../../../docs/keycloak.md?raw'
import spec from '../../../docs/SPEC.md?raw'
import upgrading from '../../../docs/upgrading.md?raw'
import reports from '../content/reports.md?raw'
import workTime from '../content/work-time.md?raw'
import { render, type Rendered } from '../lib/markdown'

interface Source {
  /** File name used by links between documents. */
  file: string
  text: string
}

// Demote the headings of each decision record by one level (code blocks in them have no # lines).
const decisions = ['# Architecture decisions', ...[adr1, adr2, adr3].map((t) => t.replace(/^(#+) /gm, '#$1 '))].join('\n\n')

const sources = {
  'country-profiles': { file: 'country-profiles.md', text: countries },
  'work-time': { file: 'work-time.md', text: workTime },
  reports: { file: 'reports.md', text: reports },
  'admin-guide': { file: 'admin-guide.md', text: admin },
  helm: { file: 'helm.md', text: helm },
  airgap: { file: 'airgap.md', text: airgap },
  upgrading: { file: 'upgrading.md', text: upgrading },
  keycloak: { file: 'keycloak.md', text: keycloak },
  addons: { file: 'addons.md', text: addons },
  // The open questions at the end of the spec are internal working notes.
  spec: { file: 'SPEC.md', text: spec.replace(/\n## 14\. Open Questions[\s\S]*$/, '\n') },
  'architecture-decisions': { file: 'adr', text: decisions },
} satisfies Record<string, Source>

export type DocSlug = keyof typeof sources
export const docSlugs = Object.keys(sources) as DocSlug[]

export function isDocSlug(value: string): value is DocSlug {
  return Object.hasOwn(sources, value)
}

const slugByFile = new Map<string, DocSlug>(docSlugs.map((s) => [sources[s].file, s]))

/** Site URL for a relative link in a document; null for files the site does not publish. */
function resolve(from: DocSlug, href: string): string | null {
  if (href.startsWith('#')) return `/docs/${from}${href}`
  const [path, hash] = href.split('#')
  const name = path.replace(/\/$/, '').replace(/^(\.\/|\.\.\/docs\/)/, '')
  const slug = slugByFile.get(name)
  return slug ? `/docs/${slug}${hash ? `#${hash}` : ''}` : null
}

const cache = new Map<DocSlug, Rendered>()

export function docPage(slug: DocSlug): Rendered {
  let page = cache.get(slug)
  if (!page) {
    page = render(sources[slug].text, (href) => resolve(slug, href))
    cache.set(slug, page)
  }
  return page
}

/** Plain source text, for the search on the documentation page. */
export function docText(slug: DocSlug): string {
  return sources[slug].text
}
