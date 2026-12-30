// SPDX-License-Identifier: Apache-2.0
//
// The plugin before the app downloaded its program and gave Claude the sandbox's tools. The app does both now, with a plugin of its own, so
// what is left here is this notice. The manifest keeps both options: Claude Code shows a value only while a manifest declares it, and the app reads
// them when it connects.
import type { Register } from 'claude-code'

export const NOTICE =
  'explosive-sandbox is a macOS app now, and this plugin has no tools. Get the app at github.com/entelekheia-ai/explosive-sandbox/releases, ' +
  'open it and click Connect. Your policy, history and options stay.'

export const register: Register = on => {
  on('session.start', async ($, e, next) => {
    const started = await next(e)
    $.ui.toast(NOTICE, { timeoutMs: 20_000 })
    return started
  })
}
