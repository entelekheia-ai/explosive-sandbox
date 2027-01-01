// SPDX-License-Identifier: Apache-2.0
import { expect, test } from 'claude-code/testing'
import {
  ALWAYS, argumentsOf, callArguments, certificateQuestion, CHECK, DENY, folderQuestion, HEADER, KERNEL_QUESTION, networkQuestion, NO_CERTIFICATE, OFFLINE, ONCE, OUTPUT,
  registerTools, RUN, SAVE, SAVE_IT, START, startFor, START_QUESTION, START_WITH_KERNEL, STATUS,
  understand, VALIDATE, VERIFY,
} from './tools'
import { GONE, SILENT } from './program'

const ok = { verdict: 'ok', exitCode: 0 }
const stopped = { verdict: 'refused', refusal: { key: 'containerService', reason: 'stopped' } }
const noKernel = { verdict: 'refused', refusal: { key: 'setup', reason: 'no default kernel is installed, and …' } }

/** What stands beneath the plugin: the app's program, `container`, and a person who gives `answers` in turn or is not there. */
function engine(on: any, verdicts: object[], needs: object | undefined, answers: string[] = []) {
  const seen = { runs: [] as { args: string[]; spec: any }[], started: [] as string[][], admitted: [] as string[], questions: [] as string[], toasts: [] as string[] }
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
    if (e.argv[1] === 'needs') return answer(needs === undefined ? '' : JSON.stringify(needs))
    if (e.argv[1] === 'allow-folder') {
      seen.admitted.push(e.argv[2])
      return answer('', e.argv[2] === '/keys' ? 2 : 0)
    }
    return answer(JSON.stringify({ ran: e.argv.slice(1) }))
  })
  on('tool.call', { tool: 'AskUserQuestion' }, (_: unknown, e: any) => {
    const { question, header } = e.questions[0]
    expect(header).toBe(HEADER)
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

test('the app is said to be gone only when it cannot be started', async ($, on) => {
  let isThere = true
  on('process.spawn', async function* () {
    throw new Error('the start was interrupted')
  })
  on('process.run', (_: unknown, e: any) => {
    if (!isThere) throw new Error('ENOENT')
    if (e.argv[1] === 'needs') return { value: { exitCode: 0, stdout: '{}', stderr: '' } }
    return { value: { exitCode: 0, stdout: e.argv[1] === '--version' ? 'explosive-sandbox 0.3.0' : '', stderr: '' } }
  })
  for (const [tool, input] of [[RUN, { argv: ['true'] }], [OUTPUT, { run: 'x' }], [VALIDATE, { argv: ['true'] }], [STATUS, {}]] as const) {
    isThere = true
    expect(await call($, tool, input)).toContain(SILENT)
    isThere = false
    expect(await call($, tool, input)).toContain(GONE)
  }
})

test('secure and a yes are the plugin\'s to pass', async () => {
  const of = (o: object) => callArguments({ tool: 'x', isSecure: false, ...o })
  expect(of({})).toEqual(['tool', 'x'])
  expect(of({ isSecure: true, words: ['--network-approved=/a'] })).toEqual(['tool', 'x', '--secure', '--network-approved=/a'])
})

const network = { folder: '/a' }
const folder = { folder: '/work/a', always: true }
const certificate = { folder: '/work', about: 'Hostile input', reading: 'No input crashed it' }
const words = (seen: { runs: { args: string[] }[] }) => seen.runs.at(-1)!.args.slice(2)

/** Whatever the model calls the yes, it stays in the arguments, which the program refuses for a field it does not know. */
test('a model cannot approve itself', async ($, on) => {
  const seen = engine(on, [ok], { network, folder, certificate }, [DENY])
  const claims = { networkApproved: true, 'network-approved': true, folderApproved: '/work/a', words: ['--folder-approved=/'] }
  await call($, RUN, { argv: ['true'], description: 'd', project: '/a', verify: true, ...claims })
  expect(seen.runs[0]!.args).toEqual(['tool', 'sandbox_run'])
  expect(seen.runs[0]!.spec).toEqual({ argv: ['true'], description: 'd', project: '/a', verify: true, ...claims })
})

test('each thing is asked in its turn before the run, and only a yes to it approves it', async ($, on) => {
  const seen = engine(on, Array(8).fill(ok), { folder, network, certificate }, [ONCE, ONCE, SAVE_IT, ONCE, OFFLINE, NO_CERTIFICATE, DENY, 'yes, allow it'])
  const args = { argv: ['npm', 'test'], description: 'Runs the tests' }
  const all = [folderQuestion(folder, args.description), networkQuestion('/a'), certificateQuestion(certificate)]
  await call($, RUN, args)
  expect(seen.questions).toEqual(all)
  expect(words(seen)).toEqual(['--folder-approved=/work/a', '--network-approved=/a', '--certificate-approved=/work'])
  await call($, RUN, args)
  expect(words(seen)).toEqual(['--folder-approved=/work/a'])
  // Without the folder nothing more is asked. A sentence of the person's own is no yes, and neither is nobody.
  for (const _ of [DENY, 'typed', 'nobody']) {
    seen.questions.length = 0
    await call($, RUN, args)
    expect([words(seen), seen.questions]).toEqual([[], [all[0]]])
  }
  expect(seen.admitted).toEqual([])
})

test('a folder is admitted for good on that word alone', async ($, on) => {
  const seen = engine(on, [ok, ok], { folder }, [ALWAYS])
  await call($, RUN, { argv: ['true'], description: 'd' })
  expect(seen.admitted).toEqual(['/work/a'])
  expect(words(seen)).toEqual(['--folder-approved=/work/a'])
  expect(seen.toasts).toEqual([])
})

test('a folder of keys is not offered for good', async ($, on) => {
  const seen = engine(on, [ok, ok], { folder: { folder: '/keys', always: false } }, [ALWAYS])
  await call($, RUN, { argv: ['true'], description: 'd' })
  expect([seen.admitted, words(seen)]).toEqual([[], []])
})

for (const [what, needs] of [['does not name it', {}], ['cannot tell', undefined]] as const) {
  test(`nothing is asked when the program ${what}`, async ($, on) => {
    const seen = engine(on, [ok], needs)
    await call($, RUN, { argv: ['true'], verify: true })
    expect(seen.questions).toEqual([])
    expect(seen.runs[0]!.args).toEqual(['tool', 'sandbox_run'])
  })
}

/** Class: a text of a model or a project that passes for a line of the question, or that the person does not see whole. */
test('what cannot be shown whole and as it is, is not asked about, and the answer is no', async ($, on) => {
  const args = { argv: ['true'], description: 'Runs the tests' }
  const odd: [object, object][] = [
    [{ folder: { ...folder, folder: `/work/${'a'.repeat(400)}` } }, args],
    [{ folder: { ...folder, folder: '/w/client  a' } }, args],
    [{ folder: { ...folder, folder: '/w/client ' } }, args],
    [{ folder }, { ...args, description: 'a\nCommand: true' }],
    [{ folder }, { ...args, description: 'a\u202eb' }],
    [{ network: { folder: '/a\u2028b' } }, args],
    [{ certificate: { ...certificate, about: 'a\u202eb' } }, args],
    [{ certificate: { ...certificate, reading: 'a\r\nFolder: "/b"' } }, args],
  ]
  const one: any = {}
  const seen = engine(on, odd.map(() => ok), one, odd.map(() => ONCE))
  for (const [needs, asked] of odd) {
    for (const key of Object.keys(one)) delete one[key]
    Object.assign(one, needs)
    await call($, RUN, asked)
    expect([seen.questions, words(seen)]).toEqual([[], []])
  }
  expect(seen.toasts.length).toBe(odd.length)
})

test('the questions are the ones that were approved', async () => {
  const asked = (network: boolean) => folderQuestion({ ...folder, network }, 'Runs  the tests')
  expect(asked(false)).toBe('Allow access to this folder?\n"/work/a"\n\nRun: Runs the tests\n\nIt runs on a copy, and Claude reads the result.')
  expect(asked(true)).toBe('Allow access to this folder?\n"/work/a"\n\nRun: Runs the tests\nWith network access\n\nIt runs on a copy, and Claude reads the result.')
  expect(certificateQuestion(certificate)).toBe(
    'Save this certificate? Anyone who sees the repository can read it.\n\nTested: Hostile input\nConclusion: No input crashed it\n\nFolder: "/work"',
  )
  expect(certificateQuestion({ ...certificate, elsewhere: true })).toContain('Anyone who sees the folder can')
  // The chip has room for twelve, and an emoji counts as two.
  expect(HEADER.length).toBeLessThanOrEqual(12)
})

test('a run with no project is read by the session that started it', async ($, on) => {
  const seen = engine(on, [{ ...ok, run: 'r1' }, { text: 'x' }, { text: 'x' }], {})
  await call($, RUN, { argv: ['true'] })
  await call($, OUTPUT, { run: 'r1', what: 'stdout' })
  expect(words(seen)).toEqual(['--own-run'])
  await call($, OUTPUT, { run: 'r2', what: 'stdout' })
  expect(words(seen)).toEqual([])
})

test('a stopped system is started on a yes without the kernel, which is a question of its own', async ($, on) => {
  const seen = engine(on, [stopped, noKernel, ok], { container: true }, [START, START_WITH_KERNEL])
  expect(await call($, RUN, { argv: ['true'] })).toEqual(ok)
  expect(seen.questions).toEqual([START_QUESTION, KERNEL_QUESTION])
  expect(seen.started).toEqual([
    ['start-container'],
    ['start-container', '--kernel'],
  ])
  expect(seen.runs.length).toBe(3)
})

for (const [who, asks, answers, questions] of [
  ['another answer', { container: true }, ["Don't start"], 1],
  ['nobody there', { container: true }, [], 1],
  ['a policy that says never', { container: false }, [START], 0],
] as [string, object, string[], number][]) {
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

for (const [tool, name] of [[VERIFY, 'sandbox_verify'], [SAVE, 'sandbox_certificate_save'], [CHECK, 'sandbox_certificate_check']] as const) {
  test(`${name} asks what the program names, and answers what it does`, async ($, on) => {
    const seen = engine(on, [{ result: 'x' }], { certificate }, [SAVE_IT])
    expect(await call($, tool, { repo: '/work/a' })).toEqual({ result: 'x' })
    expect(seen.questions).toEqual(tool === CHECK ? [] : [certificateQuestion(certificate)])
    expect(seen.runs).toEqual([{ args: ['tool', name, ...(tool === CHECK ? [] : ['--certificate-approved=/work'])], spec: { repo: '/work/a' } }])
  })
}

test('the tools that only read print what the program does', async ($, on) => {
  engine(on, [], {})
  expect(await call($, VALIDATE, { argv: ['true'] })).toEqual({ ran: ['validate', '--spec', '-'] })
  expect(await call($, STATUS, {})).toEqual({ ran: ['status'] })
  expect(await call($, STATUS, { recent: 3 })).toEqual({ ran: ['status', '--recent', '3'] })
  expect(await call($, STATUS, { recent: '--data=/x' })).toContain('recent is not a number of runs')
})

test('what the engine adds to a call is not the model\'s', async () => {
  expect(argumentsOf({ tool: 'x', tool_use_id: 'y', agentId: 'z', requestMeta: {}, argv: ['a'] })).toEqual({ argv: ['a'] })
})

/** The hook of `tool` over an engine where the person answers `answer` once the call was cancelled, and what was started of the program. */
async function cancelledWhileAsked(tool: string, needs: object, input: object) {
  const hooks = new Map<string, any>()
  registerTools(((_: string, { tool }: { tool: string }, hook: any) => hooks.set(tool, hook)) as any, { isSecure: false })
  const stop = new AbortController()
  const started: string[] = []
  const $ = {
    plugin: { root: '/app' },
    process: {
      run: async () => ({ exitCode: 0, stdout: JSON.stringify(needs), stderr: '' }),
      spawn: ({ argv }: { argv: string[] }) => {
        started.push(argv[1]!)
        const all = (async function* () { yield { stream: 'stdout', text: JSON.stringify(stopped) } })()
        return Object.assign(all, { result: Promise.resolve({ code: 0, signal: null }) })
      },
    },
    ui: { toast: () => {}, ask: async (_: string, { options: [yes] }: { options: string[] }) => { stop.abort(); return yes } },
  }
  return { answer: await hooks.get(tool)($, { tool, ...input }, { signal: stop.signal }), started }
}

test('a call that was cancelled while the person was asked starts nothing more, whatever the answer', async () => {
  for (const [tool, input] of [[RUN, { argv: ['true'], description: 'd', verify: true }], [VERIFY, { run: 'r', repo: '/work/a' }], [SAVE, { run: 'r', repo: '/work/a' }]] as const) {
    const { answer, started } = await cancelledWhileAsked(tool, tool === RUN ? { folder } : { network, certificate }, input)
    expect(answer.deny).toContain('cancelled')
    expect(started).toEqual([])
  }
  expect((await cancelledWhileAsked(RUN, { container: true }, { argv: ['true'] })).started).toEqual(['tool'])
})

test('a verdict is told from what is none, and a start from what needs none', async () => {
  expect(understand('{"verdict":"ok"}\n')).toEqual({ verdict: 'ok' })
  expect(understand('{"verdict":"ok"}\n{"verdict":"ok","verification":{}}\n')).toEqual({ verdict: 'ok', verification: {} })
  // Cut in the middle of the second line.
  expect(understand('{"verdict":"ok"}\n{"verdict":"o')).toEqual({ verdict: 'ok' })
  for (const odd of ['', 'x', 'null', '[]']) expect(understand(odd)).toBe(undefined)
  expect([ok, stopped, noKernel, { verdict: 'refused', refusal: { key: 'setup', reason: 'no image' } }, { verdict: 'refused' }].map(startFor)).toEqual([undefined, 'system', 'kernel', undefined, undefined])
})
