import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp } from 'vue'

const error = vi.hoisted(() => vi.fn())
vi.mock('vue-sonner', () => ({ toast: { error } }))

import { installErrorHandler, reportError } from './errors'

beforeEach(() => {
  error.mockClear()
  vi.spyOn(console, 'error').mockImplementation(() => {})
})

describe('errors', () => {
  it('shows a toast and logs for an uncaught component error', () => {
    const app = createApp({})
    installErrorHandler(app)
    app.config.errorHandler!(new Error('boom'), null, '')
    expect(error).toHaveBeenCalledTimes(1)
    expect(error.mock.calls[0][1]).toMatchObject({ description: 'boom' })
    expect(console.error).toHaveBeenCalled()
  })

  it('reports a startup failure', () => {
    reportError('startup', new Error('no backend'))
    expect(error).toHaveBeenCalledTimes(1)
    expect(error.mock.calls[0][0]).toContain('backend')
  })
})
