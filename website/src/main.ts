import { createApp } from 'vue'
import '@fontsource/roboto/400.css'
import '@fontsource/roboto/500.css'
import '@fontsource/roboto/600.css'
import '@fontsource/roboto/700.css'
import '@fontsource/roboto-mono/400.css'
import '@fontsource/roboto-mono/500.css'
import vuetify from './plugins/vuetify'
import router from './router'
import App from './App.vue'
import './assets/site.css'

createApp(App).use(vuetify).use(router).mount('#app')
