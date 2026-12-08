// SPDX-License-Identifier: Apache-2.0
import { expect, test } from 'claude-code/testing'
import { isStoppedSystem, QUESTION, RUN_TOOL, START_ARGV } from './register'

const verdict = (v: object) => JSON.stringify(v)
const stopped = verdict({ verdict: 'refused', refusal: { key: 'containerService', reason: 'stopped' } })

test('only a refusal keyed containerService is a stopped system', async () => {
  expect(isStoppedSystem({ result: stopped })).toBe(true)
  expect(isStoppedSystem({ text: stopped })).toBe(true)
  expect(isStoppedSystem({ result: verdict({ verdict: 'refused', refusal: { key: 'setup' } }) })).toBe(false)
  expect(isStoppedSystem({ result: verdict({ verdict: 'ok' }) })).toBe(false)
  expect(isStoppedSystem({ result: 'not json' })).toBe(false)
  expect(isStoppedSystem({ deny: 'no', result: stopped })).toBe(false)
})

test('a yes may install the kernel, and the question says so', async () => {
  expect(START_ARGV).toEqual(['container', 'system', 'start', '--enable-kernel-install'])
  expect(QUESTION.includes('680 MB')).toBe(true)
})

test('any other result passes through untouched, and nothing is started', async ($, on) => {
  const started: string[][] = []
  on('process.run', (_, e) => {
    started.push([...e.argv])
    return { exitCode: 0, stdout: '', stderr: '' }
  })
  on('tool.call', { tool: RUN_TOOL }, () => ({ result: verdict({ verdict: 'ok' }) }))
  const got = await $.tool.call({ tool: RUN_TOOL, argv: ['true'] })
  expect(JSON.parse(String(got.result)).verdict).toBe('ok')
  expect(started).toEqual([])
})

test('with nobody to answer, the refusal stands and nothing is started', async ($, on) => {
  const started: string[][] = []
  let calls = 0
  on('process.run', (_, e) => {
    started.push([...e.argv])
    return { exitCode: 0, stdout: '', stderr: '' }
  })
  on('tool.call', { tool: RUN_TOOL }, () => {
    calls += 1
    return { result: stopped }
  })
  const got = await $.tool.call({ tool: RUN_TOOL, argv: ['true'] })
  expect(isStoppedSystem(got)).toBe(true)
  expect(started).toEqual([])
  expect(calls).toBe(1)
})
