// SPDX-License-Identifier: Apache-2.0
//
// The sandbox pane: who holds a queue slot, who waits and how the last runs ended, beside the chat.
// `/explosive-sandbox-status` opens it, and it only shows. While it is open it looks every two seconds at the files the app's program
// keeps, which starts no process, and asks the program for the status when one of them changed.
import type { Elements, EngineInterface, On } from 'claude-code'
import { offer, program, READ_MS } from './program'

export const PANE = 'explosive-sandbox-status'
export const COMMAND = 'explosive-sandbox-status'

const PERIOD_MS = 2000
const RECENT = 10

/**
 * How often the status is asked for although no file changed: while a run is live, since one whose process was killed changes no file, and
 * after no answer.
 */
const AGAIN_MS = 10_000

/** An entry of the status document, with the fields the pane reads. Any of them can be missing or odd. */
type Entry = {
  project?: unknown
  elapsedMs?: unknown
  envelope?: { data?: Record<string, any> | null }
  usage?: { hostMiB?: unknown } | null
  waitsFor?: unknown
}

export type Status = {
  /** The version that answered; missing in the document of an older one. */
  program?: { version?: unknown; oldDays?: unknown } | null
  budget: { memoryBudgetMiB: number; maxConcurrent: number; heldMiB: number }
  /** The Mac's memory; missing when it cannot be read, and in the document of an older version. */
  machine?: { memoryMiB?: unknown; pressure?: unknown; roomFor?: unknown } | null
  holders: Entry[]
  waiters: Entry[]
  recent: Entry[]
  takenAt?: unknown
}

/** What one read gave: a document, why the sandbox refused one, or nothing that could be understood. */
export type Answer = { status: Status } | { problem: string } | undefined

/**
 * `text` on one line, without control, bidirectional or invisible characters, and with at most two marks on a
 * letter: it comes from other runs.
 */
export function plain(text: unknown, max = 60): string {
  if (typeof text !== 'string') return ''
  const visible = text.replace(/[\p{C}\p{Zl}\p{Zp}\p{DI}\u2800\s]+/gu, ' ').replace(/(\p{M}{2})\p{M}+/gu, '$1')
  const kept = [...visible.trim()]
  return kept.length > max ? `${kept.slice(0, max - 1).join('')}…` : kept.join('')
}

/** `22 s`, `4 min`, `3 h`, `2 d`; empty for what is no duration. */
export function duration(ms: unknown): string {
  if (typeof ms !== 'number' || !(ms >= 0)) return ''
  if (ms < 1000) return `${Math.floor(ms)} ms`
  const s = Math.floor(ms / 1000)
  if (s < 60) return `${s} s`
  if (s < 3600) return `${Math.floor(s / 60)} min`
  if (s < 86_400) return `${Math.floor(s / 3600)} h`
  return `${Math.floor(s / 86_400)} d`
}

/** Reads the JSON text of an answer. */
export function understand(text: unknown): Answer {
  if (typeof text !== 'string') return undefined
  let v: any
  try {
    v = JSON.parse(text)
  } catch {
    return undefined
  }
  if (v?.ok === false && typeof v.refusal?.reason === 'string') return { problem: plain(v.refusal.reason, 300) }
  const lists = [v?.holders, v?.waiters, v?.recent]
  const numbers = [v?.budget?.memoryBudgetMiB, v?.budget?.maxConcurrent, v?.budget?.heldMiB]
  if (!numbers.every(Number.isFinite) || !lists.every(Array.isArray)) return undefined
  return { status: v }
}

const UNNAMED: Record<string, string> = {
  'inline-files': 'inline files',
  'unnamed-project': 'unnamed project',
  'unreadable-spec': 'unreadable spec',
}

/** The run's name; a run with no project says so, since its identifier could be a real folder's name. */
function nameOf(e: Entry): string {
  const unnamed = e?.envelope?.data?.unnamed
  if (typeof unnamed === 'string') return `(${Object.hasOwn(UNNAMED, unnamed) ? UNNAMED[unnamed] : plain(unnamed)})`
  return plain(e?.project) || '(unknown run)'
}

/**
 * What the caller says the run is for, in quotes since it is the caller's word, and the command itself, each for a line of its own: on one, a description could
 * pass for the command and push it out of sight. Nothing without either.
 */
export function said(e: Entry): [description: string, command: string] | undefined {
  const { description, argv, argvCut } = e?.envelope?.data ?? {}
  const text = plain(description, 120)
  if (!text || !Array.isArray(argv)) return undefined
  const command = plain(argv.filter(item => typeof item === 'string').join(' '), 80)
  return command ? [`“${text}”`, `$ ${command}${argvCut === true && !command.endsWith('…') ? '…' : ''}`] : undefined
}

const mib = (n: unknown) => (typeof n === 'number' ? `${n} MiB` : '')
const join = (...parts: string[]) => parts.filter(p => p !== '').join(' · ')

/** `510 MiB`, `1.3 GiB`, rounded down; empty for what is no size. */
export function memory(n: unknown): string {
  if (typeof n !== 'number' || !(n >= 0) || !Number.isFinite(n)) return ''
  return n < 1024 ? `${Math.floor(n)} MiB` : `${Math.floor((n / 1024) * 10) / 10} GiB`
}

/**
 * What the runs at work reserve, as the queue compares it with the budget: 128 MiB more for each virtual machine. A slot that cannot be
 * read counts as the whole budget already.
 */
export function reserved({ budget, holders }: Status): number {
  const machines = holders.filter(held => held?.envelope && held.envelope.data?.backend !== 'macos-native')
  return budget.heldMiB + 128 * machines.length
}

/** What the runs at work use of the Mac's memory; empty when none has said. */
export function inUse(holders: Entry[]): string {
  const known = holders.map(held => held?.usage?.hostMiB).filter((n): n is number => typeof n === 'number' && n >= 0)
  if (known.length === 0) return ''
  return `${known.length < holders.length ? 'at least ' : ''}${memory(known.reduce((a, b) => a + b, 0))} in use`
}

/** That the version is old, once it is; empty before. */
export function age(program: Status['program']): string {
  const { version, oldDays } = program ?? {}
  if (typeof oldDays !== 'number' || !(oldDays >= 1)) return ''
  return `Version ${plain(version, 20)} is ${Math.floor(oldDays)} days old. Open the app to look for a new one.`
}

const PRESSURE: Record<string, string> = { normal: 'normal', warning: 'high', critical: 'critical' }

/** The memory of the Mac and what it leaves for runs; empty when the document does not say. */
export function mac(machine: Status['machine']): string {
  const size = memory(machine?.memoryMiB)
  const { pressure, roomFor } = machine ?? {}
  if (size === '' || typeof pressure !== 'string' || !Object.hasOwn(PRESSURE, pressure) || typeof roomFor !== 'number') return ''
  return `Mac ${size} · memory pressure ${PRESSURE[pressure]} · ${roomFor > 0 ? `room for ${roomFor} more` : 'no room for another now'}`
}

const WAITS_FOR: Record<string, string> = {
  slot: 'for a run to end',
  budget: 'for reserved memory',
  memory: 'for free memory',
  pressure: 'for less memory pressure',
  native: 'for the native run to end',
}

/** What a run that waits is waiting for; empty when it did not say, or for something this version does not know. */
export function waitsFor(e: Entry): string {
  const what = e?.waitsFor
  return typeof what === 'string' && Object.hasOwn(WAITS_FOR, what) ? WAITS_FOR[what]! : ''
}

/** What stands after the name of a run that holds a slot or waits for one. */
export function queued(e: Entry): string {
  const data = e?.envelope?.data
  return join(duration(e?.elapsedMs), waitsFor(e), plain(data?.backend), mib(data?.ceilingMiB))
}

/** How a run ended, and the colour that says it. */
export function ended(e: Entry): { kind: string; color?: string; detail: string } {
  const data = e?.envelope?.data
  const v = data?.verdict
  const kind = plain(v?.verdict) || 'unknown'
  const color = kind === 'ok' ? 'success' : kind === 'refused' || kind === 'interrupted' ? 'warning' : 'error'
  const ago = duration(e?.elapsedMs)
  return {
    kind,
    color: kind === 'unknown' ? undefined : color,
    detail: join(
      kind === 'refused' ? plain(v?.refusal?.key) : duration(v?.durationMs),
      kind === 'refused' ? '' : mib(v?.peakMiB),
      ago && `started ${ago} ago`,
    ),
  }
}

/** The verdicts that say the run failed or was stopped at a limit. */
const FAILED = ['exit_nonzero', 'oom', 'timeout', 'disk_limit', 'pid_limit']

/** The colour of a verdict's mark in an app; one this version does not know is neutral. */
export function mark(kind: string): 'success' | 'warning' | 'error' | 'inactive' {
  if (kind === 'ok') return 'success'
  if (kind === 'refused' || kind === 'interrupted') return 'warning'
  return FAILED.includes(kind) ? 'error' : 'inactive'
}

/** How much of `whole` `part` takes, in whole percent; a part that is not nothing is at least two, to be seen. */
export function share(part: number, whole: number): number {
  if (!(part > 0)) return 0
  if (!(whole > 0)) return 100
  return Math.min(100, Math.max(2, Math.round((part / whole) * 100)))
}

/** The moments between two times of the document, or undefined when one is missing or odd. */
function between(from: unknown, to: unknown): number | undefined {
  if (typeof from !== 'string' || typeof to !== 'string') return undefined
  // Nine digits of a second are more than every engine reads.
  const [a, b] = [from, to].map(t => Date.parse(t.replace(/(\.\d{3})\d+/, '$1')))
  return b! >= a! ? b! - a! : undefined
}

/** How long a run has held its slot and how long it waited for it; all of it counts as held when not told apart. */
export function times(e: Entry, takenAt: unknown): { held: string; waited: string } {
  const held = between(e?.envelope?.data?.heldSince, takenAt)
  if (held === undefined) return { held: duration(e?.elapsedMs), waited: '' }
  const before = typeof e?.elapsedMs === 'number' ? e.elapsedMs - held : 0
  return { held: duration(held), waited: before >= 1000 ? `waited ${duration(before)}` : '' }
}

/**
 * The address that shows a run's container in Orchard, an app that manages Apple's containers. Only for a run
 * that has one, and only from a name of the form this binary gives: the entry is a file other processes write.
 */
export function orchardAddress(e: Entry): string | undefined {
  const name = runName(e)
  return name && e.envelope?.data?.backend === 'apple-container' ? `orchard://container/es-${name}` : undefined
}

/** The address that shows a run in this plugin's app, whatever its backend and whether or not it ended. */
export function appAddress(e: Entry): string | undefined {
  const name = runName(e)
  return name && `explosive-sandbox://run/${name}`
}

/** A run's name as this binary gives it, and as its versions up to 0.1.2 did: `owner` in `crates/core/src/context.rs`. */
const RUN_NAME = /^r[1-9]\d{0,9}-(\d{1,20}-\d{8}T\d{15}Z|[0-9A-Fa-f]{1,32}-\d{1,20})$/

/** The run's name, only in a form a run has: it goes into an address. */
function runName(e: Entry): string | undefined {
  const name = e?.envelope?.data?.localName
  return typeof name === 'string' && RUN_NAME.test(name) ? name : undefined
}

/** The burst of the app's icon, on nothing. It holds no text of a run. */
const BURST = 'M75 14Q60 47 87 45Q62 57 81 81Q47 59 33 84Q44 60 12 65Q40 48 15 31Q46 44 39 19Q47 43 75 14Z'

function burst(isRunning: boolean): string {
  const [light, dark] = isRunning ? ['#ffd45e', '#f04a00'] : ['#b9b7b1', '#8f8d87']
  return (
    '<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40" viewBox="0 0 100 100">' +
    '<style>.on{transform-origin:50% 50%;animation:glow 2.4s ease-in-out infinite}' +
    '@keyframes glow{50%{transform:scale(.88);opacity:.75}}' +
    '@media (prefers-reduced-motion:reduce){.on{animation:none}}</style>' +
    `<defs><radialGradient id="g"><stop offset="0" stop-color="${light}"/><stop offset="1" stop-color="${dark}"/></radialGradient></defs>` +
    `<path ${isRunning ? 'class="on" ' : ''}d="${BURST}" fill="url(#g)" stroke="${dark}" stroke-width="3" stroke-linejoin="round"/></svg>`
  )
}
const RUNNING = burst(true)
const IDLE = burst(false)

/** The most slots drawn one by one; more are drawn as one level. */
const MAX_SEGMENTS = 12

const waitedMs = (e: Entry) => (typeof e?.elapsedMs === 'number' ? e.elapsedMs : -1)

/** Shows an address in an application; absent when that is not installed. */
type Opener = ((address: string) => void) | undefined

/**
 * The pane where text is proportional and boxes are drawn as an app's: the desktop app, VS Code and mobile.
 * What runs now comes first and large. The terminal has a drawing of its own, in the render hook.
 */
function drawApp(
  { Box, Text, Button, Svg }: Pick<Elements['desktop'], 'Box' | 'Text' | 'Button' | 'Svg'>,
  status: Status,
  openOrchard: Opener,
  openApp: Opener,
) {
  const { budget, holders, waiters, recent } = status
  const atMost = holders.some(held => !held?.envelope) ? 'up to ' : ''
  // The name gives way when the row is narrow; what stands beside it does not.
  const line = (left: any, right: any) => (
    <Box flexDirection="row" justifyContent="space-between" alignItems="center" gap={1}>
      <Box flexDirection="row" alignItems="center" gap={0.8} flexGrow={1} flexShrink={1} minWidth={0}>
        {left}
      </Box>
      <Box flexShrink={0}>{right}</Box>
    </Box>
  )
  const small = (text: string) =>
    text !== '' && (
      <Text dimColor size="footnote" tabular wrap="truncate-end">
        {text}
      </Text>
    )
  const name = (e: Entry) => (e?.envelope ? nameOf(e) : '(a run that cannot be read)')
  const what = (e: Entry) => join(plain(e?.envelope?.data?.backend), mib(e?.envelope?.data?.ceilingMiB)) || 'no details'
  const button = (key: string, label: string, open: Opener, address: string | undefined) =>
    open && address && <Button key={key} label={label} onPress={() => open(address)} />
  const alone = holders.length === 1
  const card = (held: Entry, at: number) => {
    const { held: running, waited } = times(held, status.takenAt)
    const buttons = [
      button(`orchard-${at}`, 'Open in Orchard', openOrchard, orchardAddress(held)),
      button(`app-${at}`, 'Open in app', openApp, appAddress(held)),
    ].filter(Boolean)
    return (
      <Box flexDirection="column" gap={0.6} borderStyle="round" borderColor="promptBorder" paddingX={1.2} paddingY={0.7}>
        <Box flexDirection="row" alignItems="center" gap={1}>
          {alone && <Svg source={RUNNING} alt="Running" width={40} height={40} />}
          <Box flexDirection="column" flexGrow={1} flexShrink={1} minWidth={0}>
            <Text weight="semibold" size={alone ? 'heading' : 'body'} wrap="truncate-end">
              {name(held)}
            </Text>
            {small(what(held))}
            {said(held)?.map(small)}
          </Box>
        </Box>
        {line(
          <Text size={alone ? 'title' : 'body'} weight="medium" tabular>
            {running || 'running'}
          </Text>,
          small(waited),
        )}
        {buttons.length > 0 && (
          <Box flexDirection="row" gap={1}>
            {buttons}
          </Box>
        )}
      </Box>
    )
  }
  const segments =
    budget.maxConcurrent >= 1 && budget.maxConcurrent <= MAX_SEGMENTS ? Math.floor(budget.maxConcurrent) : 0
  // The queue has no order: whoever tries first when a slot opens gets it. So the longest wait comes first,
  // and no row is given a position.
  const longest = [...waiters].sort((a, b) => waitedMs(b) - waitedMs(a))
  return (
    <Box flexDirection="column" gap={1.4}>
      <Box flexDirection="column" gap={0.7}>
        {holders.length === 0 ? (
          <Box flexDirection="row" alignItems="center" gap={1} borderStyle="round" borderColor="promptBorder" paddingX={1.2} paddingY={0.7}>
            <Svg source={IDLE} alt="Idle" width={40} height={40} />
            <Text dimColor>Nothing is running.</Text>
          </Box>
        ) : (
          holders.map(card)
        )}
        {segments > 0 ? (
          <Box flexDirection="row" gap={0.4}>
            {Array.from({ length: segments }, (_, i) => (
              <Box flexGrow={1} height={0.3} backgroundColor={i < holders.length ? 'suggestion' : 'promptBorder'} />
            ))}
          </Box>
        ) : (
          <Box width="100%" height={0.3} backgroundColor="promptBorder">
            <Box width={`${share(holders.length, budget.maxConcurrent)}%`} height={0.3} backgroundColor="suggestion" />
          </Box>
        )}
        {line(
          small(`${holders.length} of ${budget.maxConcurrent} slots`),
          small(`${atMost}${reserved(status)} of ${budget.memoryBudgetMiB} MiB`),
        )}
        {small(inUse(holders))}
        {small(mac(status.machine))}
        {small(age(status.program))}
      </Box>
      {waiters.length > 0 && (
        <Box flexDirection="column" gap={0.4}>
          <Text weight="semibold">{`${waiters.length} waiting`}</Text>
          {longest.map(waiter => (
            <Box flexDirection="column">
              {line(<Text wrap="truncate-end">{name(waiter)}</Text>, small(join(waitsFor(waiter), duration(waiter?.elapsedMs))))}
              {said(waiter)?.map(small)}
            </Box>
          ))}
        </Box>
      )}
      <Box flexDirection="column" gap={0.5}>
        <Text weight="semibold">Last runs</Text>
        {recent.length === 0 && small('No run has ended yet.')}
        {recent.map((run, at) => {
          const data = run?.envelope?.data
          const verdict = data?.verdict
          const kind = plain(verdict?.verdict) || 'unknown'
          const since = duration(between(data?.endedAt, status.takenAt))
          const ago = since && `${since} ago`
          const ran = duration(verdict?.durationMs)
          // A run that ended well needs no more than its line; what went wrong has a second one, which also
          // leaves the name its room in a narrow pane.
          const why =
            kind === 'ok'
              ? ''
              : kind === 'refused'
                ? plain(verdict?.refusal?.key)
                : join(ran && `ran ${ran}`, mib(verdict?.peakMiB))
          return (
            <Box flexDirection="column">
              {line(
                [
                  <Text color={mark(kind)} size="footnote">
                    ●
                  </Text>,
                  <Text wrap="truncate-end">{name(run)}</Text>,
                ],
                <Box flexDirection="row" alignItems="center" gap={1}>
                  {small(why ? kind : join(kind, ago))}
                  {button(`app-ended-${at}`, 'Open in app', openApp, appAddress(run))}
                </Box>,
              )}
              {why && <Box paddingLeft={1.8}>{small(join(why, ago))}</Box>}
              {said(run)?.map(text => <Box paddingLeft={1.8}>{small(text)}</Box>)}
            </Box>
          )
        })}
      </Box>
    </Box>
  )
}

/** Where a person installs Orchard, and this plugin's own app. */
const ORCHARD = '/Applications/Orchard.app'
const APP = '/Applications/Explosive Sandbox.app'

async function isInstalled($: EngineInterface, application: string): Promise<boolean> {
  try {
    return await $.fs.exists(application)
  } catch {
    return false
  }
}

/**
 * Shows a run in `application`. `open` is the system's; the address is one of [`orchardAddress`] or
 * [`appAddress`].
 */
async function openIn($: EngineInterface, application: string, address: string): Promise<void> {
  try {
    if ((await $.process.run(['/usr/bin/open', '-a', application, address], { timeoutMs: READ_MS })).exitCode === 0) return
  } catch {
    // Said below.
  }
  $.ui.toast(`${application.slice('/Applications/'.length, -'.app'.length)} could not be opened.`)
}

/** The status, from the app's program. A refusal is an answer, whatever the exit code. */
async function ask($: EngineInterface): Promise<Answer> {
  try {
    const argv = [program($), 'status', '--for-a-person', '--recent', String(RECENT)]
    return understand((await $.process.run(argv, { timeoutMs: READ_MS })).stdout)
  } catch {
    return undefined
  }
}

/** The files of the queue and the journal as they are now: the same text means that none changed. */
async function filesNow($: EngineInterface, folders: string[]): Promise<string> {
  const of = async (folder: string) => {
    try {
      return (await $.fs.list(folder)).map(f => `${f.name}:${f.size}:${f.mtimeMs}`).sort().join()
    } catch {
      return 'none'
    }
  }
  return (await Promise.all(folders.map(of))).join('\n')
}

/**
 * The status `ms` later, with the time that passed added to every run's. What it said of the Mac goes once it is old: with no run
 * nothing asks again, and the memory of the Mac changes all the same.
 */
export function aged(status: Status, ms: number): Status {
  const older = (runs: Entry[]) =>
    runs.map(run => (typeof run?.elapsedMs === 'number' ? { ...run, elapsedMs: run.elapsedMs + ms } : run))
  const takenAt = typeof status.takenAt === 'string' ? Date.parse(status.takenAt) : NaN
  return {
    ...status,
    ...(ms >= AGAIN_MS ? { machine: undefined } : {}),
    ...(Number.isNaN(takenAt) ? {} : { takenAt: new Date(takenAt + ms).toISOString() }),
    holders: older(status.holders),
    waiters: older(status.waiters),
    recent: older(status.recent),
  }
}

// The module's own state: a reload starts it over, and the first tick after it fills it again.
let answer: Answer
let asked = false
let timer: { cancel: () => void } | undefined
let busy = false
let isOrchardHere = false
let isAppHere = false
/** Where the program keeps the queue and the journal, once it said. */
let folders: string[] | undefined
/** What `filesNow` gave just before the status was asked for. */
let files: string | undefined
let read: Answer
let readAt = 0

function stop(): void {
  timer?.cancel()
  timer = undefined
  // The next opening starts from "Reading", never from what was true before.
  answer = undefined
  asked = false
  files = undefined
}

async function tick($: EngineInterface): Promise<void> {
  if (busy) return
  busy = true
  const mine = timer
  try {
    const pane = (await $.ui.panes()).find(p => p.id === PANE)
    // The close event stops the timer; this is for a close no event told of.
    if (!pane) {
      // Not when it was opened again while the question was asked.
      if (timer === mine) stop()
      return
    }
    if (!pane.isPlaced) return
    folders ??= (await offer($))?.watch
    const now = folders && (await filesNow($, folders))
    const at = await $.clock.now()
    const isLive = read && 'status' in read && read.status.holders.length + read.status.waiters.length > 0
    const isOld = at - readAt >= AGAIN_MS
    if (!asked || now === undefined || now !== files || (isOld && (isLive || !read))) {
      const got = await ask($)
      // Closed meanwhile: nothing more is asked, and what was read is not kept.
      if (timer !== mine) return
      ;[read, readAt, files] = [got, at, now]
    }
    if (timer !== mine) return
    if (!asked) {
      isOrchardHere = await isInstalled($, ORCHARD)
      isAppHere = await isInstalled($, APP)
    }
    if (timer !== mine) return
    answer = read && 'status' in read ? { status: aged(read.status, at - readAt) } : read
    asked = true
    $.ui.invalidate('ui.render')
  } catch {
    // A tick that fails leaves the last drawing; the next one tries again.
  } finally {
    busy = false
  }
}

function start($: EngineInterface): void {
  // Always a new one, so a tick that began under the old one ends without touching it.
  timer?.cancel()
  timer = $.clock.every(PERIOD_MS, () => void tick($))
  void tick($)
}

/** At the start of a session: the command, and the looking again when a reload left the pane open, since it stops the timer. */
export async function startPane($: EngineInterface): Promise<void> {
  await $.command.register({
    name: COMMAND,
    description: 'Show the sandbox queue and the last runs in a pane',
    immediate: true,
  })
  if ((await $.ui.panes()).some(p => p.id === PANE)) start($)
}

export function registerPane(on: On): void {
  on('command.run', { command: COMMAND }, async $ => {
    const opened = await $.ui.open({ id: PANE, title: 'Sandbox' })
    // Also when it is not drawn yet: it stays open, and a tick asks nothing until a surface draws it.
    start($)
    if (!opened.isPlaced) return { text: `The sandbox pane is not shown yet: ${opened.reason}` }
    return { text: 'Sandbox pane opened.' }
  })

  on('ui.close', { id: PANE }, async ($, e, next) => {
    const closed = await next(e)
    // Another plugin may keep it open.
    if (!(await $.ui.panes()).some(p => p.id === PANE)) stop()
    return closed
  })

  on('ui.render', { component: 'Pane', requestId: PANE }, ($, e) => {
    const { Box, Text } = $.ui.resolve(e)
    if (!answer) {
      const text = asked ? 'The sandbox does not answer. Open the Explosive Sandbox app: it says what is missing.' : 'Reading the queue…'
      return (
        <Box flexDirection="column">
          <Text dimColor>{text}</Text>
        </Box>
      )
    }
    if ('problem' in answer) {
      return (
        <Box flexDirection="column">
          <Text color="warning">The queue cannot be read.</Text>
          <Text>{answer.problem}</Text>
        </Box>
      )
    }
    if (e.surface !== 'terminal') {
      const opener = (isHere: boolean, application: string): Opener =>
        isHere ? address => void openIn($, application, address) : undefined
      return drawApp($.ui.resolve(e), answer.status, opener(isOrchardHere, ORCHARD), opener(isAppHere, APP))
    }
    const { budget, holders, waiters, recent } = answer.status
    // A slot whose entry cannot be read counts as the whole budget, so the sum is then a maximum.
    const atMost = holders.some(held => !held?.envelope) ? 'up to ' : ''
    const row = (held: Entry) => (
      <Box flexDirection="column">
        <Text wrap="truncate-end">{held?.envelope ? nameOf(held) : '(a run that cannot be read)'}</Text>
        <Text dimColor wrap="truncate-end">
          {queued(held) || 'no details'}
        </Text>
        {said(held)?.map(text => <Text dimColor wrap="truncate-end">{text}</Text>)}
      </Box>
    )
    return (
      <Box flexDirection="column" gap={1}>
        <Text dimColor tabular>
          {[
            `${holders.length} of ${budget.maxConcurrent} slots · ${atMost}${reserved(answer.status)} of ${budget.memoryBudgetMiB} MiB`,
            inUse(holders),
            mac(answer.status.machine),
            age(answer.status.program),
          ]
            .filter(Boolean)
            .join('\n')}
        </Text>
        <Box flexDirection="column">
          <Text weight="semibold">{`Running (${holders.length})`}</Text>
          {holders.length === 0 && <Text dimColor>Nothing is running.</Text>}
          {holders.map(row)}
        </Box>
        <Box flexDirection="column">
          <Text weight="semibold">{`Waiting (${waiters.length})`}</Text>
          {waiters.length === 0 && <Text dimColor>Nothing is waiting.</Text>}
          {waiters.map(row)}
        </Box>
        <Box flexDirection="column">
          <Text weight="semibold">Last runs</Text>
          {recent.length === 0 && <Text dimColor>No run has ended yet.</Text>}
          {recent.map(r => {
            const { kind, color, detail } = ended(r)
            return (
              <Box flexDirection="column">
                <Box flexDirection="row" gap={1}>
                  <Text color={color}>{kind}</Text>
                  <Text wrap="truncate-end">{nameOf(r)}</Text>
                </Box>
                <Text dimColor wrap="truncate-end">
                  {detail || 'no details'}
                </Text>
                {said(r)?.map(text => <Text dimColor wrap="truncate-end">{text}</Text>)}
              </Box>
            )
          })}
        </Box>
      </Box>
    )
  })
}
