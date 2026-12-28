// SPDX-License-Identifier: Apache-2.0
//
// The sandbox's tools. Each call starts the app's program, which ends with it: a run is a process of its own, and an interrupted
// call sends that process, and no other, a signal to end its run. What needs a person's word is asked here.
import type { EngineInterface, On } from 'claude-code'
import { plain } from './pane'
import { GONE, offer, program, read, READ_MS } from './program'

export const RUN = 'mcp__explosive-sandbox__sandbox_run'
export const VALIDATE = 'mcp__explosive-sandbox__sandbox_validate'
export const STATUS = 'mcp__explosive-sandbox__sandbox_status'
export const VERIFY = 'mcp__explosive-sandbox__sandbox_verify'
export const SAVE = 'mcp__explosive-sandbox__sandbox_certificate_save'
export const CHECK = 'mcp__explosive-sandbox__sandbox_certificate_check'
export const OUTPUT = 'mcp__explosive-sandbox__sandbox_output'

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

/** What of a call waits for a person, as `needs` prints it: each folder as the program resolved it. */
type Needs = {
  folder?: { folder: string; always: boolean }
  network?: { folder: string }
  certificate?: { folder: string; elsewhere?: boolean; about: string; reading: string }
  /** Whether a stopped container system may be asked about. */
  container?: boolean
}

/** The chip beside each question. */
export const HEADER = '💥 Sandbox'

export const ONCE = 'Allow once'
export const ALWAYS = 'Always allow'
export const DENY = "Don't allow"
export const OFFLINE = 'Stay offline'
export const SAVE_IT = 'Save'
export const NO_CERTIFICATE = "Don't save"
export const START = 'Start'
export const NOT_NOW = "Don't start"
export const START_WITH_KERNEL = 'Download and start'
export const NO_KERNEL = "Don't download"

/** The most characters of a command that a question shows. */
const MAX_COMMAND = 1000

/**
 * `text` as one line of a question, or nothing when it cannot be shown there whole and exactly, in at most `most` characters: the person would then say yes to another
 * one. A line break could pass for a line of the question, and two spaces look like one.
 */
export function line(text: unknown, most: number): string | undefined {
  return typeof text === 'string' && text !== '' && plain(text, most) === text ? text : undefined
}

/** What is not seen, or not as it is, and the sign that says so here: each is written as its number. */
const UNSEEN = /[^\S ]|[\p{C}\p{Zl}\p{Zp}\p{DI}\u2800⟨]|(?<= ) |^ | $/gu

/** The command in one line, as a shell would take it, with what is not seen in it as `⟨U+000A⟩`. */
export function commandLine(argv: unknown): string | undefined {
  if (!Array.isArray(argv) || !argv.every(item => typeof item === 'string')) return undefined
  const all = argv.map(item => (/^[\w@%+=:,./-]+$/.test(item) ? item : `'${item.replace(/'/g, "'\\''")}'`)).join(' ')
  return line(all.replace(UNSEEN, c => `⟨U+${c.codePointAt(0)!.toString(16).toUpperCase().padStart(4, '0')}⟩`), MAX_COMMAND)
}

/** The description, whose spaces mean nothing. */
const sentence = (text: unknown) => (typeof text === 'string' ? line(text.replace(/ +/g, ' ').trim(), 120) : undefined)

/** Each question is nothing when a text in it cannot be shown whole. The answer is then a no. */
export function folderQuestion(folder: string, args: Record<string, unknown>): string | undefined {
  const [place, run, command] = [line(folder, 400), sentence(args.description), commandLine(args.argv)]
  if (!place || !run || !command) return undefined
  return `Allow access to this folder?\n"${place}"\n\nRun: ${run}\nCommand: ${command}\n\nIt runs on a copy, and Claude reads the result.`
}
export function networkQuestion(folder: string): string | undefined {
  const place = line(folder, 400)
  return (
    place &&
    `Check the packages of this folder?\n"${place}"\n\nIt sends package names and versions to registry.npmjs.org and crates.io, and each Swift package's address to its own host.\n` +
      'It also downloads missing archives.'
  )
}
export function certificateQuestion(asked: NonNullable<Needs['certificate']>): string | undefined {
  const [place, about, reading] = [line(asked.folder, 400), line(asked.about, 200), line(asked.reading, 1000)]
  if (!place || !about || !reading) return undefined
  const where = asked.elsewhere ? 'the folder' : 'the repository'
  return `Save this certificate? Anyone who sees ${where} can read it.\n\nTested: ${about}\nConclusion: ${reading}\n\nFolder: "${place}"`
}
export const START_QUESTION = "Start Apple's container system?\nThis run needs it, and it is stopped."
export const KERNEL_QUESTION = "Download the Linux kernel?\nApple's container system needs it to run. It is about 680 MB."

/** The option that the person chose. Whatever is none of them is the last, which is a no: another answer, a dismissal, nobody there, and no question to ask. */
async function chooses<T extends string>($: EngineInterface, question: string | undefined, options: readonly [T, ...T[]]): Promise<T> {
  const no = options[options.length - 1]!
  if (!question) {
    $.ui.toast('The sandbox did not ask you: a text of the run is too long to show, or hides something. The answer was no.')
    return no
  }
  try {
    const said = await $.ui.ask(question, { header: HEADER, options })
    return options.find(option => option === said) ?? no
  } catch {
    return no
  }
}

/** What of a call of the tool `tool` waits for the person. Nothing when the program does not say: it refuses then what they would have been asked. */
async function needs($: EngineInterface, tool: string, args: object, isSecure: boolean): Promise<Needs> {
  return (await read($, ['needs', tool, ...(isSecure ? ['--secure'] : [])], JSON.stringify(args))) ?? {}
}

/** What a call that was cancelled answers. It starts nothing more: nobody waits for it. */
const CANCELLED = { deny: 'The call was cancelled.' }

/**
 * Asks the person what the call waits for, in turn, and gives what they said yes to as options of the program; nothing when the call was cancelled
 * meanwhile. The words are this module's own: no argument of the model's is one.
 */
async function words($: EngineInterface, signal: AbortSignal, tool: string, args: Record<string, unknown>, isSecure: boolean): Promise<string[] | undefined> {
  const { folder, network, certificate } = await needs($, tool, args, isSecure)
  const all: string[] = []
  if (folder) {
    const said = await chooses($, folderQuestion(folder.folder, args), folder.always ? [ONCE, ALWAYS, DENY] : [ONCE, DENY])
    if (signal.aborted) return undefined
    // Without its folder there is no run, and nothing more to ask.
    if (said === DENY) return all
    if (said === ALWAYS) await admits($, folder.folder)
    all.push(`--folder-approved=${folder.folder}`)
  }
  if (network) {
    if ((await chooses($, networkQuestion(network.folder), [ONCE, OFFLINE])) === ONCE) all.push(`--network-approved=${network.folder}`)
    if (signal.aborted) return undefined
  }
  if (certificate) {
    if ((await chooses($, certificateQuestion(certificate), [SAVE_IT, NO_CERTIFICATE])) === SAVE_IT) all.push(`--certificate-approved=${certificate.folder}`)
  }
  return signal.aborted ? undefined : all
}

/** Has the program add `folder` to the policy. Where it cannot, the run still has its yes, and why is said. */
async function admits($: EngineInterface, folder: string): Promise<void> {
  const why = await $.process.run([program($), 'allow-folder', folder], { timeoutMs: READ_MS }).then(
    done => (done.exitCode === 0 ? undefined : done.stderr.trim()),
    String,
  )
  if (why !== undefined) $.ui.toast(`The folder was allowed for this run only${why ? `: ${plain(why, 200)}` : ''}`)
}

type Asked = { tool: string; isSecure: boolean; words?: string[] }

/** The arguments of one call. */
export function callArguments({ tool, isSecure, words = [] }: Asked): string[] {
  return ['tool', tool, ...(isSecure ? ['--secure'] : []), ...words]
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
  const [question, yes, no] = what === 'kernel' ? [KERNEL_QUESTION, START_WITH_KERNEL, NO_KERNEL] : [START_QUESTION, START, NOT_NOW]
  if ((await chooses($, question, [yes, no])) !== yes || signal.aborted) return false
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
const READ_ONLY = ['sandbox_validate', 'sandbox_status', 'sandbox_certificate_check', 'sandbox_output']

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
  /** The runs that this session started, by their names: those with no project are read by no other. */
  const own = new Set<string>()

  on('tool.run', { tool: RUN }, async ($, e, next) => {
    if (pending >= MAX_PENDING) return { deny: `${MAX_PENDING} runs of this session are already waiting or at work; wait for one to end.` }
    pending += 1
    try {
      const args = argumentsOf(e)
      // Asked before the run, which then holds no slot while the person thinks.
      const said = await words($, next.signal, 'sandbox_run', args, options.isSecure)
      if (!said) return CANCELLED
      const asked = { tool: 'sandbox_run', isSecure: options.isSecure, words: said }
      let verdict = await carryOut($, args, asked)
      // Twice at most: a stopped system can also turn out to have no kernel.
      for (let turn = 0; turn < 2 && !('problem' in verdict); turn += 1) {
        const what = startFor(verdict)
        if (!what || !(await needs($, 'sandbox_run', args, options.isSecure)).container || !(await starts($, next.signal, what))) break
        if (next.signal.aborted) return CANCELLED
        verdict = await carryOut($, args, asked)
      }
      if (typeof verdict.run === 'string') own.add(verdict.run)
      return 'problem' in verdict ? { deny: verdict.problem } : { result: JSON.stringify(verdict) }
    } finally {
      pending -= 1
    }
  })

  for (const [tool, name, asks] of [
    [VERIFY, 'sandbox_verify', true],
    [SAVE, 'sandbox_certificate_save', true],
    [CHECK, 'sandbox_certificate_check', false],
    [OUTPUT, 'sandbox_output', false],
  ] as const) {
    let atWork = 0
    on('tool.run', { tool }, async ($, e, next) => {
      if (atWork >= MAX_PENDING_OTHERS) return { deny: `${MAX_PENDING_OTHERS} ${name} calls are already at work; wait for one to end.` }
      atWork += 1
      try {
        const args = argumentsOf(e)
        const yes = asks ? await words($, next.signal, name, args, options.isSecure) : tool === OUTPUT && own.has(String(args.run)) ? ['--own-run'] : []
        if (!yes || next.signal.aborted) return CANCELLED
        const said = await carryOut($, args, { tool: name, isSecure: options.isSecure, words: yes })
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
