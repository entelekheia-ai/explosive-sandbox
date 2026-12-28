// SPDX-License-Identifier: Apache-2.0
//
// The sandbox's tools. Each call starts the app's program, which ends with it: a run is a process of its own, and an interrupted
// call sends that process, and no other, a signal to end its run. What needs a person's word is asked here.
import type { EngineInterface, On } from 'claude-code'
import { plain } from './pane'
import { GONE, offer, program, read } from './program'

export const RUN = 'mcp__explosive-sandbox__sandbox_run'
export const VALIDATE = 'mcp__explosive-sandbox__sandbox_validate'
export const STATUS = 'mcp__explosive-sandbox__sandbox_status'
export const VERIFY = 'mcp__explosive-sandbox__sandbox_verify'
export const SAVE = 'mcp__explosive-sandbox__sandbox_certificate_save'
export const CHECK = 'mcp__explosive-sandbox__sandbox_certificate_check'

/** The most runs of a session at once, waiting or at work: each is a process, and an unbounded burst is nobody's intent. */
export const MAX_PENDING = 4
/** The most calls at once of each tool that compares or checks. */
export const MAX_PENDING_OTHERS = 2

/** What the engine puts beside the model's arguments. */
const RESERVED = ['tool', 'tool_use_id', 'agentId', 'requestMeta']

/** The model's arguments alone. */
export function argumentsOf(e: object): Record<string, unknown> {
  return Object.fromEntries(Object.entries(e).filter(([key]) => !RESERVED.includes(key)))
}

/** The keys of the policy that wait for a person's word, as `validate` names them. */
type Need = 'verifyNetwork' | 'containerService'

export const ALLOW = 'Allow this time'
export const OFFLINE = 'Stay offline'
export const START = 'Start it'
export const START_WITH_KERNEL = 'Start it and download the kernel'
export const NOT_NOW = 'Not now'

/**
 * The question names the folder as the program resolved it, whole: what the model wrote can be a link, or too long to be read. It is on a line of its
 * own, in quotes that it cannot close, since the names of folders can read as a sentence of the question.
 */
export function networkQuestion(project: string): string {
  return (
    `Claude asks to check the packages of this folder with the places they come from:\n\n${JSON.stringify(project)}\n\nThat sends the names and ` +
    'versions of npm packages to registry.npmjs.org, those of vendored crates to crates.io, and the address of each Swift package\'s repository ' +
    'to its own host, and downloads the archives that are missing here. Allow it?'
  )
}
export const START_QUESTION = "Apple's container system is stopped, so the sandbox refused the run. Start it and run again?"
export const KERNEL_QUESTION =
  "Apple's container system has no Linux kernel yet, so no container can run. Start it and download the kernel, about 680 MB?"

/** Asks the person and says whether they chose `yes`. Whatever is not that answer is a no: another one, a dismissal, nobody there. */
async function agrees($: EngineInterface, question: string, yes: string, no: string): Promise<boolean> {
  try {
    return (await $.ui.ask(question, [yes, no])) === yes
  } catch {
    return false
  }
}

/** What the policy leaves to the person for `spec`. When it cannot be told, the start of `container` is: asking once too often costs a click. */
async function needs($: EngineInterface, spec: object): Promise<{ asks: Need[]; project?: unknown }> {
  const said = await read($, ['validate', '--spec', '-'], JSON.stringify(spec))
  if (said?.ok === false) return { asks: [] }
  return Array.isArray(said?.asks) ? { asks: said.asks, project: said.resolved?.project } : { asks: ['containerService'] }
}

/** What a call that was cancelled answers. It starts nothing more: nobody waits for it. */
const CANCELLED = { deny: 'The call was cancelled.' }

/** The folder whose packages the person let the network be asked about, if they did. One that cannot be shown whole and as it is, is not asked about. */
async function approves($: EngineInterface, spec: object): Promise<string | undefined> {
  const { asks, project } = await needs($, spec)
  if (!asks.includes('verifyNetwork') || typeof project !== 'string' || plain(project, 400) !== project) return undefined
  return (await agrees($, networkQuestion(project), ALLOW, OFFLINE)) ? project : undefined
}

type Asked = { tool: string; isSecure: boolean; approved?: string | undefined }

/** The arguments of one call. The approval is this module's own answer, and is never read from what the model sent. */
export function callArguments({ tool, isSecure, approved }: Asked): string[] {
  return ['tool', tool, ...(isSecure ? ['--secure'] : []), ...(approved ? [`--network-approved=${approved}`] : [])]
}

/** The last whole answer the program printed: a run prints its verdict, and then the verdict with what was asked beside it. */
export function understand(printed: string): Record<string, any> | undefined {
  for (const line of printed.trim().split('\n').reverse()) {
    try {
      const said = JSON.parse(line)
      if (said && typeof said === 'object' && !Array.isArray(said)) return said
    } catch {
      // A line that was cut.
    }
  }
  return undefined
}

/**
 * Starts the program for one call, with the model's arguments as they came, and waits for it however long it takes. Leaving the loop, as an
 * interrupted call does, ends the process with a signal.
 */
async function carryOut($: EngineInterface, args: object, asked: Asked): Promise<Record<string, any> | { problem: string }> {
  let printed = ''
  let said = ''
  try {
    const child = $.process.spawn({ argv: [program($), ...callArguments(asked)], input: JSON.stringify(args) })
    for await (const { stream, text } of child) {
      if (stream === 'stdout') printed += text
      else said = (said + text).slice(-2000)
    }
  } catch {
    if (!printed) return { problem: GONE }
  }
  const status = asked.tool === 'sandbox_run' ? ' without a verdict; sandbox_status shows whether the run is recorded' : ' without an answer'
  return understand(printed) ?? { problem: `The program ended${status}.${said && ` It said: ${said.trim()}`}` }
}

/** Which start would let the run that `verdict` refuses go on, if one would. */
export function startFor(verdict: Record<string, any>): 'system' | 'kernel' | undefined {
  if (verdict.verdict !== 'refused') return undefined
  if (verdict.refusal?.key === 'containerService') return 'system'
  const reason = verdict.refusal?.reason
  return verdict.refusal?.key === 'setup' && typeof reason === 'string' && /default kernel/.test(reason) ? 'kernel' : undefined
}

/**
 * Asks to start the container system, and starts it on a yes, unless the call was cancelled meanwhile. The app's program does it: it finds `container`,
 * checks its signature, and keeps from it what this session's environment says of another one.
 */
async function starts($: EngineInterface, signal: AbortSignal, what: 'system' | 'kernel'): Promise<boolean> {
  const [question, yes] = what === 'kernel' ? [KERNEL_QUESTION, START_WITH_KERNEL] : [START_QUESTION, START]
  if (!(await agrees($, question, yes, NOT_NOW)) || signal.aborted) return false
  let why = ''
  try {
    // With no time limit: a kernel is about 680 MB, and `run` would end a slow download after ten minutes. A cancelled call ends it.
    const child = $.process.spawn({ argv: [program($), 'start-container', ...(what === 'kernel' ? ['--kernel'] : [])] })
    let said = ''
    for await (const { text } of child) said = (said + text).slice(-2000)
    if ((await child.result).code === 0) return true
    why = said.trim().slice(-200)
  } catch (e) {
    why = String(e).slice(0, 200)
  }
  $.ui.toast(`The container system did not start${why ? `: ${why}` : ''}`)
  return false
}

/** The tools that change nothing. The others run something, or write a file in the project or beside the journal. */
const READ_ONLY = ['sandbox_validate', 'sandbox_status', 'sandbox_certificate_check']

/** At the start of a session: the tools as the app's program describes them. Without the program there are none, and that is said. */
export async function startTools($: EngineInterface): Promise<void> {
  const offered = await offer($)
  if (!offered) $.ui.toast(GONE)
  for (const { name, description, inputSchema } of offered?.tools ?? []) {
    const isReadOnly = READ_ONLY.includes(name) ? { isReadOnly: true as const } : {}
    await $.tool.register({ name, description: description ?? '', inputSchema, isConcurrencySafe: true, ...isReadOnly })
  }
}

export function registerTools(on: On, options: { isSecure: boolean }): void {
  let pending = 0

  on('tool.run', { tool: RUN }, async ($, e, next) => {
    if (pending >= MAX_PENDING) return { deny: `${MAX_PENDING} runs of this session are already waiting or at work; wait for one to end.` }
    pending += 1
    try {
      const args = argumentsOf(e)
      const { verify, certificate, ...rest } = args
      // A declaration rests on a comparison. Asked before the run, which then holds no slot while the person thinks.
      const compares = verify === true || certificate !== undefined
      const approved = compares ? await approves($, rest) : undefined
      if (next.signal.aborted) return CANCELLED
      const asked = { tool: 'sandbox_run', isSecure: options.isSecure, approved }
      let verdict = await carryOut($, args, asked)
      // Twice at most: a stopped system can also turn out to have no kernel.
      for (let turn = 0; turn < 2 && !('problem' in verdict); turn += 1) {
        const what = startFor(verdict)
        if (!what || !(await needs($, rest)).asks.includes('containerService') || !(await starts($, next.signal, what))) break
        if (next.signal.aborted) return CANCELLED
        verdict = await carryOut($, args, asked)
      }
      return 'problem' in verdict ? { deny: verdict.problem } : { result: JSON.stringify(verdict) }
    } finally {
      pending -= 1
    }
  })

  for (const [tool, name, compares] of [
    [VERIFY, 'sandbox_verify', true],
    [SAVE, 'sandbox_certificate_save', true],
    [CHECK, 'sandbox_certificate_check', false],
  ] as const) {
    let atWork = 0
    on('tool.run', { tool }, async ($, e, next) => {
      if (atWork >= MAX_PENDING_OTHERS) return { deny: `${MAX_PENDING_OTHERS} ${name} calls are already at work; wait for one to end.` }
      atWork += 1
      try {
        const args = argumentsOf(e)
        // As a run in that folder, which the program resolves and the policy admits, or not.
        const approved = compares ? await approves($, { argv: ['true'], project: args.repo, backend: 'apple-container' }) : undefined
        if (next.signal.aborted) return CANCELLED
        const said = await carryOut($, args, { tool: name, isSecure: options.isSecure, approved })
        return 'problem' in said ? { deny: said.problem } : { result: JSON.stringify(said) }
      } finally {
        atWork -= 1
      }
    })
  }

  on('tool.run', { tool: VALIDATE }, async ($, e) => {
    const said = await read($, ['validate', '--spec', '-'], JSON.stringify(argumentsOf(e)))
    return said ? { result: JSON.stringify(said) } : { deny: GONE }
  })

  on('tool.run', { tool: STATUS }, async ($, e) => {
    const { recent } = argumentsOf(e)
    if (recent !== undefined && !(Number.isInteger(recent) && Number(recent) >= 0)) return { deny: 'recent is not a number of runs' }
    const said = await read($, ['status', ...(recent === undefined ? [] : ['--recent', String(recent)])])
    return said ? { result: JSON.stringify(said) } : { deny: GONE }
  })
}
