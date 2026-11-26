<script setup lang="ts">
import ZeimaLogo from './ZeimaLogo.vue'

interface FooterColumn {
  title: string
  label: string
  links: [text: string, to: string][]
}

const cols: FooterColumn[] = [
  { title: 'Product', label: 'Product', links: [['Features', '/#features'], ['Pricing', '/#pricing'], ['Download', '/#download']] },
  { title: 'Resources', label: 'Resources', links: [['Documentation', '/docs'], ['Self-hosting guide', '/self-hosting'], ['Changelog', '/changelog']] },
  { title: 'Company', label: 'Company', links: [['Talk to us', '/talk'], ['Contact', '/contact']] },
  { title: 'Legal', label: 'Legal', links: [['Privacy', '/privacy'], ['Imprint', '/imprint']] },
]
</script>

<template>
  <v-footer tag="footer" class="zf">
    <div class="zf__in">
      <div class="zf__cols">
        <div class="zf__brand">
          <router-link to="/" aria-label="Zeima home" class="zf__logo">
            <ZeimaLogo :size="26" />
            <span class="zf__word">zeima</span>
          </router-link>
          <span style="color:var(--mut);max-width:28em">Local-first time tracking and work-time management for your system tray.</span>
        </div>
        <nav v-for="c in cols" :key="c.title" :aria-label="c.label" class="zf__col">
          <span class="zf__head">{{ c.title }}</span>
          <router-link v-for="l in c.links" :key="l[0]" :to="l[1]" class="z-link" style="text-decoration:none">{{ l[0] }}</router-link>
        </nav>
      </div>
      <div class="zf__legal">© [YEAR] [COMPANY NAME]. Zeima is in alpha.</div>
    </div>
  </v-footer>
</template>

<style>
.zf.v-footer { display: block; width: 100%; padding: 0; border-top: 1px solid var(--bd); background: var(--bg2) !important; color: var(--fg) !important; font-size: 14px; line-height: 22px; border-radius: 0; }
.zf__in { max-width: 1280px; margin: 0 auto; padding: 56px 32px 40px; display: flex; flex-direction: column; gap: 40px; }
.zf__cols { display: flex; flex-wrap: wrap; gap: 40px 64px; }
.zf__brand { flex: 2 1 280px; display: flex; flex-direction: column; gap: 12px; }
.zf__logo { display: flex; align-items: center; gap: 10px; text-decoration: none; }
.zf__word { font-size: 20px; line-height: 1; font-weight: 600; letter-spacing: -0.03em; }
.zf__col { flex: 1 1 140px; display: flex; flex-direction: column; gap: 10px; }
.zf__head { font-weight: 600; font-size: 13px; letter-spacing: .06em; text-transform: uppercase; color: var(--mut); }
.zf__legal { padding-top: 24px; border-top: 1px solid var(--bd); color: var(--mut); font-size: 13px; }
@media (max-width: 600px) { .zf__in { padding: 40px 16px 32px; } }
</style>
