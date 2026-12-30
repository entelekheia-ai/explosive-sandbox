// SPDX-License-Identifier: Apache-2.0
import { expect, test } from 'claude-code/testing'
import { NOTICE } from './register'

test('a session is told once where the app is, and starts as it would', async ($, on) => {
  const told: string[] = []
  on('ui.toast', (_: unknown, e: any) => {
    told.push(e.text)
    return { value: undefined }
  })
  on('session.start', () => ({ cwd: '/work' }))
  await $.session.start({ cwd: '/work', surface: 'terminal', isInteractive: true })
  expect(told).toEqual([NOTICE])
})
