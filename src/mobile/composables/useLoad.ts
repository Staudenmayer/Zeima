import { ref } from 'vue'
import { errorMessage } from '@/lib/ipc'

/** Loading and error state of one page's data. `load` again retries; a reload keeps what is shown. */
export function useLoad(fetch: () => Promise<unknown>) {
  const loading = ref(true)
  const error = ref('')
  let request = 0

  async function load() {
    const mine = ++request
    error.value = ''
    try {
      await fetch()
    } catch (err) {
      if (mine === request) error.value = errorMessage(err)
    }
    if (mine === request) loading.value = false
  }
  return { loading, error, load }
}
