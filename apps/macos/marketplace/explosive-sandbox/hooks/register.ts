// SPDX-License-Identifier: Apache-2.0
import type { Register } from 'claude-code'
import { registerPane, startPane } from './pane'
import { registerTools, startTools } from './tools'

export const register: Register = (on, options) => {
  on('session.start', async ($, e, next) => {
    // Before the first prompt, which can then use them.
    await startTools($)
    const started = await next(e)
    await startPane($)
    return started
  })
  registerPane(on)
  registerTools(on, { isSecure: options.secure === 'true' })
}
