// SPDX-License-Identifier: Apache-2.0
//
// When a sandbox run is refused because Apple's container system is stopped and the policy did not
// let the run start it (`containerService: refuse`), ask the person whether to start it now. On yes,
// start it and run the same call once more; on no, or when the start fails, the refusal stands.
// Nothing here changes the policy: it runs what the person would type in a terminal, after they
// said yes.
import type { Register } from 'claude-code'
import { registerPane } from './pane'

/** The one tool whose refusal this mod answers. */
export const RUN_TOOL = 'mcp__plugin_explosive-sandbox_explosive-sandbox__sandbox_run'

/** The answer that starts the system; any other answer leaves the refusal. */
export const START = 'Start it'

/** Whether a tool result is a verdict refused because the container system is stopped. */
export function isStoppedSystem(answer: { deny?: string; result?: unknown; text?: unknown }): boolean {
  if (answer.deny !== undefined) return false
  const raw = typeof answer.result === 'string' ? answer.result : answer.text
  if (typeof raw !== 'string') return false
  try {
    const v = JSON.parse(raw)
    return v?.verdict === 'refused' && v?.refusal?.key === 'containerService'
  } catch {
    return false
  }
}

/** The question asked: it says what a yes may download, since the start installs a missing kernel. */
export const QUESTION =
  "Apple's container system is stopped, so the sandbox refused the run. Start it and run again? " +
  'If no Linux kernel is installed yet, starting it downloads one (about 680 MB).'

/** The start command: the person was told about the kernel, so a missing one is installed. */
export const START_ARGV = ['container', 'system', 'start', '--enable-kernel-install']

export const register: Register = on => {
  registerPane(on)

  on('tool.call', { tool: RUN_TOOL }, async ($, e, next) => {
    const first = await next(e)
    if (!isStoppedSystem(first)) return first

    let answer: string
    try {
      answer = await $.ui.ask(QUESTION, [START, 'Not now'])
    } catch {
      return first // dismissed, or nobody to ask
    }
    if (answer !== START) return first

    const started = await $.process.run(START_ARGV, { timeoutMs: 600_000 })
    if (started.exitCode !== 0) {
      const said = (started.stderr || started.stdout).trim().slice(0, 200)
      $.ui.toast(`container system start failed (exit ${started.exitCode})${said ? `: ${said}` : ''}`)
      return first
    }
    return next(e)
  })
}
