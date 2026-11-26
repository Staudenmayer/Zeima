import type { RouteRecordRaw } from 'vue-router'

export const routes: RouteRecordRaw[] = [
  { path: '/', name: 'home', component: () => import('../views/HomeView.vue') },
  { path: '/talk', name: 'talk', component: () => import('../views/TalkView.vue'), meta: { title: 'Talk to us' } },
  { path: '/contact', name: 'contact', component: () => import('../views/ContactView.vue'), meta: { title: 'Contact' } },
  { path: '/docs', name: 'docs', component: () => import('../views/DocsView.vue'), meta: { title: 'Documentation' } },
  { path: '/docs/:slug', name: 'doc', component: () => import('../views/DocPageView.vue'), meta: { title: 'Documentation' } },
  { path: '/self-hosting', name: 'self-hosting', component: () => import('../views/SelfHostingView.vue'), meta: { title: 'Self-hosting guide' } },
  { path: '/changelog', name: 'changelog', component: () => import('../views/ChangelogView.vue'), meta: { title: 'Changelog' } },
  { path: '/privacy', name: 'privacy', component: () => import('../views/PrivacyView.vue'), meta: { title: 'Privacy' } },
  { path: '/imprint', name: 'imprint', component: () => import('../views/ImprintView.vue'), meta: { title: 'Imprint' } },
  { path: '/:pathMatch(.*)*', name: 'not-found', component: () => import('../views/NotFoundView.vue'), meta: { title: 'Page not found' } },
]
