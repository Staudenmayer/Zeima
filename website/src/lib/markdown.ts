import MarkdownIt from 'markdown-it'

export interface Heading {
  level: number
  text: string
  id: string
}
export interface Rendered {
  title: string
  html: string
  headings: Heading[]
}

/** Maps a link target in the markdown to a site URL, or null if the site does not publish it. */
export type LinkResolver = (href: string) => string | null

// html: false, so markup in a source file is shown as text and never executed.
const md = new MarkdownIt({ html: false, linkify: false })

/** Anchor ids as GitHub builds them, so links written for the repository keep working. */
function slugify(text: string): string {
  return text.trim().toLowerCase().replace(/[^\p{L}\p{N}\s_-]/gu, '').replace(/\s/g, '-')
}

export function render(source: string, resolve: LinkResolver): Rendered {
  const tokens = md.parse(source, {})
  const headings: Heading[] = []
  const seen = new Map<string, number>()
  let title = ''

  for (let i = 0; i < tokens.length; i++) {
    const token = tokens[i]
    if (token.type === 'heading_open') {
      const text = (tokens[i + 1].children ?? []).map((c) => c.content).join('')
      const base = slugify(text)
      const n = seen.get(base) ?? 0
      seen.set(base, n + 1)
      const id = n ? `${base}-${n}` : base
      const level = Number(token.tag.slice(1))
      token.attrSet('id', id)
      if (level === 1 && !title) {
        // The page shows the first title itself.
        title = text
        tokens.splice(i, 3)
        i--
        continue
      }
      headings.push({ level, text, id })
    }
    if (token.type !== 'inline' || !token.children) continue
    // Links the site cannot serve keep their text but stop being links.
    const dropped: boolean[] = []
    for (const child of token.children) {
      if (child.type === 'link_open') {
        const href = child.attrGet('href') ?? ''
        const external = /^(https?:|mailto:)/.test(href)
        const url = external ? href : resolve(href)
        dropped.push(url === null)
        if (url === null) {
          child.tag = 'span'
          child.attrs = null
          continue
        }
        child.attrSet('href', url)
        if (external) {
          child.attrSet('target', '_blank')
          child.attrSet('rel', 'noopener noreferrer')
        }
      } else if (child.type === 'link_close' && dropped.pop()) {
        child.tag = 'span'
      }
    }
  }

  const html = md.renderer
    .render(tokens, md.options, {})
    .replace(/<table>/g, '<div class="md-table"><table>')
    .replace(/<\/table>/g, '</table></div>')
    .replace(/<pre>/g, '<pre tabindex="0">')
  return { title, html, headings }
}
