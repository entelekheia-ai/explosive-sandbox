// SPDX-License-Identifier: Apache-2.0
import { expect, test } from 'claude-code/testing'
import { ALLOW, argumentsOf, KERNEL_QUESTION, networkQuestion, OFFLINE, RUN, runArguments, START, startArguments, startFor, START_QUESTION, START_WITH_KERNEL, STATUS, understand, VALIDATE } from './tools'

const ok = { verdict: 'ok', exitCode: 0 }
const stopped = { verdict: 'refused', refusal: { key: 'containerService', reason: 'stopped' } }
const noKernel = { verdict: 'refused', refusal: { key: 'setup', reason: 'no default kernel is installed, and …' } }

/** What stands beneath the plugin: the app's program, `container`, and a person who gives `answers` in turn or is not there. */
function engine(on: any, verdicts: object[], asks: string[] | undefined, answers: string[] = []) {
  const seen = { runs: [] as { args: string[]; spec: any }[], started: [] as string[][], questions: [] as string[], toasts: [] as string[] }
  on('process.spawn', async function* (_: unknown, e: any) {
    seen.runs.push({ args: e.argv.slice(1), spec: JSON.parse(e.input) })
    const verdict = verdicts.shift()
    if (verdict) yield { stream: 'stdout', text: `${JSON.stringify(verdict)}\n` }
    if (verdict && e.argv.includes('--verify')) yield { stream: 'stdout', text: '{"result":"verified"}\n' }
    if (!verdict) yield { stream: 'stderr', text: 'killed' }
    return { value: { code: 0, signal: null } }
  })
  on('process.run', (_: unknown, e: any) => {
    const answer = (stdout: string, exitCode = 0) => ({ value: { exitCode, stdout, stderr: '' } })
    if (e.argv[1] === 'tools') return answer(JSON.stringify({ tools: [], watch: [], container: '/opt/container' }))
    if (e.argv[1] === 'system') {
      seen.started.push([...e.argv])
      return answer('')
    }
    if (e.argv[1] === 'validate') return answer(asks === undefined ? '' : JSON.stringify({ ok: true, resolved: {}, asks }))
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
    { args: ['run', '--spec', '-', '--entry', 'mcp', '--with-parent'], spec: { argv: ['true'], limits: { memoryMiB: 64 } } },
  ])
  expect(seen.questions).toEqual([])
})

test('secure and an approval are the plugin\'s to pass', async () => {
  const flags = (o: object) => runArguments({ isSecure: false, verify: false, isApproved: false, ...o }).slice(6)
  expect(flags({ isSecure: true })).toEqual(['--secure'])
  expect(flags({ verify: true })).toEqual(['--verify'])
  expect(flags({ verify: true, isApproved: true })).toEqual(['--verify', '--network-approved'])
  // An approval with nothing to approve is none.
  expect(flags({ isApproved: true })).toEqual([])
})

/** Whatever the model calls the approval, it stays in the spec, which the program refuses for a field it does not know. */
test('a model cannot approve itself', async ($, on) => {
  const seen = engine(on, [ok], ['verifyNetwork'], [OFFLINE])
  const claims = { networkApproved: true, 'network-approved': true, verifyApproved: true, isApproved: true }
  await call($, RUN, { argv: ['true'], verify: true, ...claims })
  expect(seen.runs[0]!.args.includes('--network-approved')).toBe(false)
  expect(seen.runs[0]!.spec).toEqual({ argv: ['true'], ...claims })
})

test('the network is asked for before the run, and only a yes approves it', async ($, on) => {
  const seen = engine(on, [ok, ok, ok], ['verifyNetwork', 'containerService'], [ALLOW, OFFLINE])
  const approved = async () => {
    const got = await call($, RUN, { argv: ['true'], verify: true })
    expect(got.verification).toEqual({ result: 'verified' })
    return seen.runs.at(-1)!.args.includes('--network-approved')
  }
  expect(await approved()).toBe(true)
  expect(await approved()).toBe(false)
  // Nobody there.
  expect(await approved()).toBe(false)
  const question = networkQuestion(undefined)
  expect(seen.questions).toEqual([question, question, question])
})

test('nothing is asked that the policy decides, and all is when it cannot be told', async ($, on) => {
  const seen = engine(on, [ok, ok], [])
  await call($, RUN, { argv: ['true'], verify: true })
  expect(seen.questions).toEqual([])
  expect(seen.runs[0]!.args.includes('--network-approved')).toBe(false)
})

test('a policy that cannot be told is asked about', async ($, on) => {
  const seen = engine(on, [ok], undefined, [ALLOW])
  await call($, RUN, { argv: ['true'], verify: true, project: '/work/private\u202e\n' })
  expect(seen.questions).toEqual([networkQuestion('/work/private')])
  expect(seen.questions[0]).toContain('/work/private with npm')
})

test('a stopped system is started on a yes without the kernel, which is a question of its own', async ($, on) => {
  const seen = engine(on, [stopped, noKernel, ok], ['containerService'], [START, START_WITH_KERNEL])
  expect(await call($, RUN, { argv: ['true'] })).toEqual(ok)
  expect(seen.questions).toEqual([START_QUESTION, KERNEL_QUESTION])
  expect(seen.started).toEqual([
    ['/opt/container', 'system', 'start', '--disable-kernel-install'],
    ['/opt/container', 'system', 'start', '--enable-kernel-install'],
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

test('the other two tools print what the program does', async ($, on) => {
  engine(on, [], [])
  expect((await call($, VALIDATE, { argv: ['true'] })).ok).toBe(true)
  expect(await call($, STATUS, {})).toEqual({ ran: ['status'] })
  expect(await call($, STATUS, { recent: 3 })).toEqual({ ran: ['status', '--recent', '3'] })
  expect(await call($, STATUS, { recent: '--data=/x' })).toContain('recent is not a number of runs')
})

test('what the engine adds to a call is not the model\'s', async () => {
  expect(argumentsOf({ tool: 'x', tool_use_id: 'y', agentId: 'z', requestMeta: {}, argv: ['a'] })).toEqual({ argv: ['a'] })
})

test('a verdict is told from what is none, and a start from what needs none', async () => {
  expect(understand('{"verdict":"ok"}\n')).toEqual({ verdict: 'ok' })
  for (const odd of ['', 'x', '{}', 'null', '{"ok":false}']) expect(understand(odd)).toBe(undefined)
  expect([ok, stopped, noKernel, { verdict: 'refused', refusal: { key: 'setup', reason: 'no image' } }, { verdict: 'refused' }].map(startFor)).toEqual([undefined, 'system', 'kernel', undefined, undefined])
  expect(startArguments('/x/container', 'system')).toEqual(['/x/container', 'system', 'start', '--disable-kernel-install'])
  // Never by a name, which a folder of the project in the PATH could answer.
  for (const odd of ['container', './container', null, undefined]) expect(startArguments(odd, 'system')).toBe(undefined)
})
