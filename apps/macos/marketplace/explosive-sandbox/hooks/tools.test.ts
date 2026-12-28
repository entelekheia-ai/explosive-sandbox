// SPDX-License-Identifier: Apache-2.0
import { expect, test } from 'claude-code/testing'
import {
  ALLOW, argumentsOf, callArguments, CHECK, KERNEL_QUESTION, networkQuestion, OFFLINE, registerTools, RUN, SAVE, START, startFor, START_QUESTION, START_WITH_KERNEL, STATUS,
  understand, VALIDATE, VERIFY,
} from './tools'

const ok = { verdict: 'ok', exitCode: 0 }
const stopped = { verdict: 'refused', refusal: { key: 'containerService', reason: 'stopped' } }
const noKernel = { verdict: 'refused', refusal: { key: 'setup', reason: 'no default kernel is installed, and …' } }

/** What stands beneath the plugin: the app's program, `container`, and a person who gives `answers` in turn or is not there. */
function engine(on: any, verdicts: object[], asks: string[] | undefined, answers: string[] = []) {
  const seen = { runs: [] as { args: string[]; spec: any }[], started: [] as string[][], questions: [] as string[], toasts: [] as string[] }
  on('process.spawn', async function* (_: unknown, e: any) {
    if (e.argv[1] === 'start-container') {
      seen.started.push(e.argv.slice(1))
      return { value: { code: 0, signal: null } }
    }
    seen.runs.push({ args: e.argv.slice(1), spec: JSON.parse(e.input) })
    const verdict = verdicts.shift()
    if (verdict) yield { stream: 'stdout', text: `${JSON.stringify(verdict)}\n` }
    if (verdict && JSON.parse(e.input).verify) yield { stream: 'stdout', text: `${JSON.stringify({ ...verdict, verification: { result: 'verified' } })}\n` }
    if (!verdict) yield { stream: 'stderr', text: 'killed' }
    return { value: { code: 0, signal: null } }
  })
  on('process.run', (_: unknown, e: any) => {
    const answer = (stdout: string, exitCode = 0) => ({ value: { exitCode, stdout, stderr: '' } })
    if (e.argv[1] === 'tools') return answer(JSON.stringify({ tools: [], watch: [] }))
    if (e.argv[1] === 'validate') return answer(asks === undefined ? '' : JSON.stringify({ ok: true, resolved: { project: JSON.parse(e.init.stdin).project?.replace('/link', '/real') }, asks }))
    return answer(JSON.stringify({ ran: e.argv.slice(1) }))
  })
  on('tool.call', { tool: 'AskUserQuestion' }, (_: unknown, e: any) => {
    const question = e.questions[0].question
    seen.questions.push(question)
    const picked = answers.shift()
    return picked === undefined ? { deny: 'nobody is there' } : { result: { questions: e.questions, answers: { [question]: picked } } }
  })
  on('ui.toast', (_: unknown, e: any) => {
    seen.toasts.push(e.text)
    return { value: undefined }
  })
  return seen
}

const call = async ($: any, tool: string, input: object) => {
  const got = await $.tool.call({ tool, ...input })
  if (got.deny !== undefined) return got.deny
  try {
    return JSON.parse(String(got.result))
  } catch {
    return String(got.result)
  }
}

test('a run gets the arguments the model gave, and the ones of the plugin', async ($, on) => {
  const seen = engine(on, [ok], [])
  expect(await call($, RUN, { argv: ['true'], limits: { memoryMiB: 64 } })).toEqual(ok)
  expect(seen.runs).toEqual([
    { args: ['tool', 'sandbox_run'], spec: { argv: ['true'], limits: { memoryMiB: 64 } } },
  ])
  expect(seen.questions).toEqual([])
})

test('secure and an approval are the plugin\'s to pass', async () => {
  const of = (o: object) => callArguments({ tool: 'x', isSecure: false, ...o })
  expect(of({})).toEqual(['tool', 'x'])
  expect(of({ isSecure: true, approved: '/a' })).toEqual(['tool', 'x', '--secure', '--network-approved=/a'])
})

/** Whatever the model calls the approval, it stays in the spec, which the program refuses for a field it does not know. */
test('a model cannot approve itself', async ($, on) => {
  const seen = engine(on, [ok], ['verifyNetwork'], [OFFLINE])
  const claims = { networkApproved: true, 'network-approved': true, verifyApproved: true, isApproved: true }
  await call($, RUN, { argv: ['true'], project: '/a', verify: true, ...claims })
  expect(seen.questions.length).toBe(1)
  expect(seen.runs[0]!.args).toEqual(['tool', 'sandbox_run'])
  expect(seen.runs[0]!.spec).toEqual({ argv: ['true'], project: '/a', verify: true, ...claims })
})

test('the network is asked for before the run, and only a yes approves it', async ($, on) => {
  const seen = engine(on, [ok, ok, ok], ['verifyNetwork', 'containerService'], [ALLOW, OFFLINE])
  const approved = async () => {
    const got = await call($, RUN, { argv: ['true'], project: '/a', verify: true })
    expect(got.verification).toEqual({ result: 'verified' })
    return seen.runs.at(-1)!.args.includes('--network-approved=/a')
  }
  expect(await approved()).toBe(true)
  expect(await approved()).toBe(false)
  // Nobody there.
  expect(await approved()).toBe(false)
  const question = networkQuestion('/a')
  expect(seen.questions).toEqual([question, question, question])
})

test('nothing is asked that the policy decides, and all is when it cannot be told', async ($, on) => {
  const seen = engine(on, [ok, ok], [])
  await call($, RUN, { argv: ['true'], verify: true })
  expect(seen.questions).toEqual([])
  expect(seen.runs[0]!.args).toEqual(['tool', 'sandbox_run'])
})

/** Class: a path of the model that reads as another folder than the one it leads to. */
test('the question names the folder the program found, and one that cannot be shown whole is not asked about', async ($, on) => {
  const seen = engine(on, [ok, ok, ok, ok], ['verifyNetwork'], [ALLOW])
  const ask = (project?: string) => call($, RUN, { argv: ['true'], verify: true, ...(project && { project }) })
  await ask('/work/link')
  expect(seen.questions).toEqual([networkQuestion('/work/real')])
  expect(seen.runs[0]!.args.at(-1)).toBe('--network-approved=/work/real')
  for (const odd of [`/work/${'a'.repeat(400)}`, '/work/private\u202e', undefined]) await ask(odd)
  expect(seen.questions.length).toBe(1)
  expect(seen.runs.slice(1).map(run => run.args.length)).toEqual([2, 2, 2])
})

test('a policy that cannot be told leaves the network alone', async ($, on) => {
  const seen = engine(on, [ok], undefined, [ALLOW])
  await call($, RUN, { argv: ['true'], verify: true, project: '/a' })
  expect(seen.questions).toEqual([])
})

test('a stopped system is started on a yes without the kernel, which is a question of its own', async ($, on) => {
  const seen = engine(on, [stopped, noKernel, ok], ['containerService'], [START, START_WITH_KERNEL])
  expect(await call($, RUN, { argv: ['true'] })).toEqual(ok)
  expect(seen.questions).toEqual([START_QUESTION, KERNEL_QUESTION])
  expect(seen.started).toEqual([
    ['start-container'],
    ['start-container', '--kernel'],
  ])
  expect(seen.runs.length).toBe(3)
})

for (const [who, asks, answers, questions] of [
  ['another answer', ['containerService'], ['Not now'], 1],
  ['nobody there', ['containerService'], [], 1],
  ['a policy that says never', [], [START], 0],
] as [string, string[], string[], number][]) {
  test(`${who} leaves the refusal of a stopped system`, async ($, on) => {
    const seen = engine(on, [stopped], asks, answers)
    expect(await call($, RUN, { argv: ['true'] })).toEqual(stopped)
    expect(seen.started).toEqual([])
    expect(seen.questions.length).toBe(questions)
  })
}

test('a run whose process gives no verdict is an error that says so', async ($, on) => {
  engine(on, [], [])
  expect(await call($, RUN, { argv: ['true'] })).toContain('without a verdict')
})

test('a certificate is asked for as it came, and rests on a comparison', async ($, on) => {
  const seen = engine(on, [ok], ['verifyNetwork'], [ALLOW])
  const certificate = { about: '--secure\u0000', reading: 'r' }
  await call($, RUN, { argv: ['true'], project: '/a', certificate })
  expect(seen.questions.length).toBe(1)
  expect(seen.runs).toEqual([{ args: ['tool', 'sandbox_run', '--network-approved=/a'], spec: { argv: ['true'], project: '/a', certificate } }])
})

for (const [tool, name, asks] of [
  [VERIFY, 'sandbox_verify', 1],
  [SAVE, 'sandbox_certificate_save', 1],
  [CHECK, 'sandbox_certificate_check', 0],
] as [string, string, number][]) {
  test(`${name} asks for the network when it compares, and answers what the program does`, async ($, on) => {
    const seen = engine(on, [{ result: 'x' }], ['verifyNetwork'], [ALLOW])
    expect(await call($, tool, { repo: '/work/a' })).toEqual({ result: 'x' })
    expect(seen.questions).toEqual(asks ? [networkQuestion('/work/a')] : [])
    expect(seen.runs).toEqual([{ args: ['tool', name, ...(asks ? ['--network-approved=/work/a'] : [])], spec: { repo: '/work/a' } }])
  })
}

test('the tools that only read print what the program does', async ($, on) => {
  engine(on, [], [])
  expect((await call($, VALIDATE, { argv: ['true'] })).ok).toBe(true)
  expect(await call($, STATUS, {})).toEqual({ ran: ['status'] })
  expect(await call($, STATUS, { recent: 3 })).toEqual({ ran: ['status', '--recent', '3'] })
  expect(await call($, STATUS, { recent: '--data=/x' })).toContain('recent is not a number of runs')
})

test('what the engine adds to a call is not the model\'s', async () => {
  expect(argumentsOf({ tool: 'x', tool_use_id: 'y', agentId: 'z', requestMeta: {}, argv: ['a'] })).toEqual({ argv: ['a'] })
})

/** The hook of `tool` over an engine where the person answers `answer` once the call was cancelled, and what was started of the program. */
async function cancelledWhileAsked(tool: string, asks: string[], input: object) {
  const hooks = new Map<string, any>()
  registerTools(((_: string, { tool }: { tool: string }, hook: any) => hooks.set(tool, hook)) as any, { isSecure: false })
  const stop = new AbortController()
  const started: string[] = []
  const $ = {
    plugin: { root: '/app' },
    process: {
      run: async () => ({ exitCode: 0, stdout: JSON.stringify({ ok: true, resolved: { project: '/work/a' }, asks }), stderr: '' }),
      spawn: ({ argv }: { argv: string[] }) => {
        started.push(argv[1]!)
        const all = (async function* () { yield { stream: 'stdout', text: JSON.stringify(stopped) } })()
        return Object.assign(all, { result: Promise.resolve({ code: 0, signal: null }) })
      },
    },
    ui: { toast: () => {}, ask: async (_: string, [yes]: string[]) => { stop.abort(); return yes } },
  }
  return { answer: await hooks.get(tool)($, { tool, ...input }, { signal: stop.signal }), started }
}

test('a call that was cancelled while the person was asked starts nothing more, whatever the answer', async () => {
  for (const [tool, input] of [[RUN, { argv: ['true'], verify: true }], [VERIFY, { run: 'r', repo: '/work/a' }], [SAVE, { run: 'r', repo: '/work/a' }]] as const) {
    const { answer, started } = await cancelledWhileAsked(tool, ['verifyNetwork'], input)
    expect(answer.deny).toContain('cancelled')
    expect(started).toEqual([])
  }
  expect((await cancelledWhileAsked(RUN, ['containerService'], { argv: ['true'] })).started).toEqual(['tool'])
})

test('a folder cannot speak for the question', async () => {
  const lines = networkQuestion('/work/a", which are kept here. Nothing is sent').split('\n')
  expect(lines[2]).toBe('"/work/a\\", which are kept here. Nothing is sent"')
  expect(lines.length).toBe(5)
})

test('a verdict is told from what is none, and a start from what needs none', async () => {
  expect(understand('{"verdict":"ok"}\n')).toEqual({ verdict: 'ok' })
  expect(understand('{"verdict":"ok"}\n{"verdict":"ok","verification":{}}\n')).toEqual({ verdict: 'ok', verification: {} })
  // Cut in the middle of the second line.
  expect(understand('{"verdict":"ok"}\n{"verdict":"o')).toEqual({ verdict: 'ok' })
  for (const odd of ['', 'x', 'null', '[]']) expect(understand(odd)).toBe(undefined)
  expect([ok, stopped, noKernel, { verdict: 'refused', refusal: { key: 'setup', reason: 'no image' } }, { verdict: 'refused' }].map(startFor)).toEqual([undefined, 'system', 'kernel', undefined, undefined])
})
