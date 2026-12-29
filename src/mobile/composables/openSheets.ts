import { ref } from 'vue'

/** How many sheets are open: toasts move to the top then, clear of the fields and the footer buttons. */
export const openSheets = ref(0)
/** The first run covers the app; what is behind it is made inert. */
export const setupShowing = ref(false)
