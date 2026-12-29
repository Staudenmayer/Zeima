import { createApp } from 'vue'
import { createPinia } from 'pinia'
import 'unfonts.css'
import App from './App.vue'
import { router } from './plugins/router.ts'
import i18n from './plugins/i18n.ts'
import { connectBackend } from './plugins/backend.ts'
import { connectApproval, isApprovalWindow } from './plugins/approval.ts'
import { installErrorHandler, reportError } from './plugins/errors.ts'
import { isTouchUi, prepareTouchDocument } from './mobile/platform.ts'
import { useTouchRoutes } from './mobile/routes.ts'
import { touchErrorText } from './mobile/lib/errorText.ts'
import { setErrorTexts } from './lib/ipc.ts'
import './style.css'


if (isTouchUi) {
  prepareTouchDocument()
  useTouchRoutes(router)
  setErrorTexts(touchErrorText)
}

const app = createApp(App).use(createPinia()).use(router).use(i18n)
installErrorHandler(app)

// Dev only: the touch UI in a plain browser gets a mocked backend (see mobile/dev/mockBackend.ts).
// The condition is false in a production build, so the mock is not part of it.
const backend =
  import.meta.env.DEV && isTouchUi && !('__TAURI_INTERNALS__' in window)
    ? import('./mobile/dev/mockBackend.ts').then((m) => m.installMockBackend())
    : Promise.resolve()

// Load stores before mounting so the first render has data.
// The AI approval window needs no stores (and so no data commands): see plugins/approval.ts.
backend
  .then(() => (!isTouchUi && isApprovalWindow() ? connectApproval() : connectBackend(router)))
  .catch((err) => reportError('startup', err))
  .finally(() => app.mount('#app'))
