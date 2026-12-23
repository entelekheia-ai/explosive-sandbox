// SPDX-License-Identifier: Apache-2.0
//
// The sandbox pane: who holds a queue slot, who waits and how the last runs ended, beside the chat.
// `/sandbox-status` opens it. While it is open it runs the plugin's own binary for the status document every
// two seconds, and asks the plugin's MCP server when the binary does not answer; it only shows. The binary
// comes first because a call to the server also runs the person's tool hooks, which can replace the answer.
import type { EngineInterface, On } from 'claude-code'

export const PANE = 'sandbox-status'
export const COMMAND = 'sandbox-status'

/** The plugin's server, as /mcp lists it. */
export const SERVER = 'plugin:explosive-sandbox:explosive-sandbox'

const PERIOD_MS = 2000
const RECENT = 10

/** How long one run of the binary has: on its first run it downloads the release, which the server does too. */
const BINARY_MS = 10_000

/** How long the server has. A call has no limit of its own, and one that never ends would end the polling. */
const SERVER_MS = 10_000

/** How long only the server is asked after the binary did not answer. */
const REST_MS = 30_000

/** An entry of the status document, with the fields the pane reads. Any of them can be missing or odd. */
type Entry = {
  project?: unknown
  elapsedMs?: unknown
  envelope?: { data?: Record<string, any> | null }
}

export type Status = {
  budget: { memoryBudgetMiB: number; maxConcurrent: number; heldMiB: number }
  holders: Entry[]
  waiters: Entry[]
  recent: Entry[]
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
  if (typeof v?.budget?.memoryBudgetMiB !== 'number' || !lists.every(Array.isArray)) return undefined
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

const mib = (n: unknown) => (typeof n === 'number' ? `${n} MiB` : '')
const join = (...parts: string[]) => parts.filter(p => p !== '').join(' · ')

/** What stands after the name of a run that holds a slot or waits for one. */
export function queued(e: Entry): string {
  const data = e?.envelope?.data
  return join(duration(e?.elapsedMs), plain(data?.backend), mib(data?.ceilingMiB))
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

/**
 * Runs the binary the MCP server is started from, not one of the PATH; it inherits the same environment, so
 * it reads the same data directory. A refusal is an answer, whatever the exit code.
 */
async function askBinary($: EngineInterface): Promise<Answer> {
  try {
    const argv = [`${$.plugin.root}/bin/explosive-sandbox`, 'status', '--recent', String(RECENT)]
    return understand((await $.process.run(argv, { timeoutMs: BINARY_MS })).stdout)
  } catch {
    return undefined
  }
}

async function askServer($: EngineInterface): Promise<Answer> {
  try {
    // The time limit ends the wait and not the call, so a call that hangs is the only one there is.
    if (calling) return undefined
    calling = true
    const call = $.mcp.call(SERVER, 'sandbox_status', { recent: RECENT }).finally(() => {
      calling = false
    })
    const got = await Promise.race([call, $.clock.sleep(SERVER_MS).then(() => undefined)])
    if (!got) return undefined
    const texts = got.content.map(block => (block as { text?: unknown }).text)
    return got.isError ? undefined : understand(texts.at(-1))
  } catch {
    return undefined
  }
}

// The module's own state: a reload starts it over, and the first tick after it fills it again.
let answer: Answer
let asked = false
let timer: { cancel: () => void } | undefined
let busy = false
let calling = false
let restUntil = 0

function stop(): void {
  timer?.cancel()
  timer = undefined
  // The next opening starts from "Reading", never from what was true before.
  answer = undefined
  asked = false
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
    let got: Answer
    if ((await $.clock.now()) >= restUntil) {
      got = await askBinary($)
      if (!got) restUntil = (await $.clock.now()) + REST_MS
    }
    // Closed meanwhile: nothing more is asked, and what was read is not kept.
    if (timer !== mine) return
    got ??= await askServer($)
    if (timer !== mine) return
    answer = got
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

export function registerPane(on: On): void {
  on('session.start', async ($, e, next) => {
    const started = await next(e)
    await $.command.register({
      name: COMMAND,
      description: 'Show the sandbox queue and the last runs in a pane',
      immediate: true,
    })
    // A reload stops the timer and leaves the pane open.
    if ((await $.ui.panes()).some(p => p.id === PANE)) start($)
    return started
  })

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
      const text = asked ? 'The sandbox does not answer. Has /explosive-sandbox:setup run?' : 'Reading the queue…'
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
    const { budget, holders, waiters, recent } = answer.status
    // A slot whose entry cannot be read counts as the whole budget, so the sum is then a maximum.
    const atMost = holders.some(held => !held?.envelope) ? 'up to ' : ''
    const row = (held: Entry) => (
      <Box flexDirection="column">
        <Text wrap="truncate-end">{held?.envelope ? nameOf(held) : '(a run that cannot be read)'}</Text>
        <Text dimColor wrap="truncate-end">
          {queued(held) || 'no details'}
        </Text>
      </Box>
    )
    return (
      <Box flexDirection="column" gap={1}>
        <Text dimColor tabular>
          {`${holders.length} of ${budget.maxConcurrent} slots · ${atMost}${budget.heldMiB} of ${budget.memoryBudgetMiB} MiB`}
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
              </Box>
            )
          })}
        </Box>
      </Box>
    )
  })
}
