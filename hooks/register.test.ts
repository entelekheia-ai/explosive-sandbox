// SPDX-License-Identifier: Apache-2.0
import { expect, test } from 'claude-code/testing'
import { isStoppedSystem, PLACES, QUESTION, RUN_TOOL, START_ARGS } from './register'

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
  expect(START_ARGS).toEqual(['system', 'start', '--enable-kernel-install'])
  expect(QUESTION.includes('680 MB')).toBe(true)
})

test('any other result passes through untouched, and nothing is started', async ($, on) => {
  const started: string[][] = []
  on('process.run', (_, e) => {
    started.push([...e.argv])
    return { value: { exitCode: 0, stdout: '', stderr: '' } }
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
    return { value: { exitCode: 0, stdout: '', stderr: '' } }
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

/** `signature` is what codesign ends with, and `'throws'` a check that cannot run; `installed` is what there is that can run. */
function harness(on: any, answer: string, exitCode: number, signature: number | 'throws' = 0, installed = PLACES) {
  const seen = { started: [] as string[][], checked: [] as string[][], calls: 0, asked: [] as string[], toasts: [] as string[] }
  on('ui.toast', (_: unknown, e: any) => {
    seen.toasts.push(JSON.stringify(e))
    return { value: undefined }
  })
  // $.ui.ask is a tool.call of AskUserQuestion; the person's pick is its `answers`.
  on('tool.call', { tool: 'AskUserQuestion' }, (_: unknown, e: any) => {
    const question = e.questions[0].question
    seen.asked.push(question)
    return { result: { questions: e.questions, answers: { [question]: answer } } }
  })
  on('process.run', (_: unknown, e: any) => {
    if (e.argv[0] === '/bin/test') {
      const [, ...asked] = e.argv
      expect(asked).toEqual(['-f', asked[1], '-a', '-x', asked[1]])
      return { value: { exitCode: installed.includes(asked[1]) ? 0 : 1, stdout: '', stderr: '' } }
    }
    if (e.argv[0] === '/usr/bin/codesign') {
      seen.checked.push([...e.argv])
      if (signature === 'throws') throw new Error('no answer')
      return { value: { exitCode: signature, stdout: '', stderr: '' } }
    }
    seen.started.push([...e.argv])
    return { value: { exitCode, stdout: '', stderr: '' } }
  })
  on('tool.call', { tool: RUN_TOOL }, () => {
    seen.calls += 1
    return { result: seen.calls === 1 ? stopped : verdict({ verdict: 'exited', exitCode: 0 }) }
  })
  return seen
}

test('a yes starts the system with the kernel install and runs once more', async ($, on) => {
  const seen = harness(on, 'Start it', 0)
  const got = await $.tool.call({ tool: RUN_TOOL, argv: ['true'] })
  expect(JSON.parse(String(got.result)).verdict).toBe('exited')
  expect(seen.checked).toEqual([['/usr/bin/codesign', '--verify', '--strict', PLACES[0]]])
  expect(seen.started).toEqual([[PLACES[0], 'system', 'start', '--enable-kernel-install']])
  expect(seen.calls).toBe(2)
  expect(seen.asked).toEqual([QUESTION])
})

test('a no leaves the refusal and starts nothing', async ($, on) => {
  const seen = harness(on, 'Not now', 0)
  const got = await $.tool.call({ tool: RUN_TOOL, argv: ['true'] })
  expect(isStoppedSystem(got)).toBe(true)
  expect(seen.started).toEqual([])
  expect(seen.calls).toBe(1)
})

test('a start that fails leaves the refusal and does not run again', async ($, on) => {
  const seen = harness(on, 'Start it', 1)
  const got = await $.tool.call({ tool: RUN_TOOL, argv: ['true'] })
  expect(isStoppedSystem(got)).toBe(true)
  expect(seen.started.length).toBe(1)
  expect(seen.calls).toBe(1)
})

test('container is taken from the second place when the first has none', async ($, on) => {
  const seen = harness(on, 'Start it', 0, 0, PLACES.slice(1))
  await $.tool.call({ tool: RUN_TOOL, argv: ['true'] })
  expect(seen.started.map(argv => argv[0])).toEqual([PLACES[1]])
})

for (const [what, signature, installed, why] of [
  ['with a signature that is not valid', 1, PLACES, 'is not valid'],
  ['whose check does not end', 143, PLACES, 'could not be found valid'],
  ['whose check cannot run', 'throws', PLACES, 'could not be found valid'],
  ['that is not installed', 0, [], PLACES[1]],
] as const) {
  test(`a container ${what} is not started, the refusal stands, and a toast says why`, async ($, on) => {
    const seen = harness(on, 'Start it', 0, signature, [...installed])
    const got = await $.tool.call({ tool: RUN_TOOL, argv: ['true'] })
    expect(isStoppedSystem(got)).toBe(true)
    expect(seen.started).toEqual([])
    expect(seen.calls).toBe(1)
    expect(seen.toasts.length).toBe(1)
    expect(seen.toasts[0].includes(why)).toBe(true)
  })
}
