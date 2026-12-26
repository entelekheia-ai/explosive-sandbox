// SPDX-License-Identifier: Apache-2.0
//
// When a sandbox run is refused because Apple's container system is stopped and the policy did not
// let the run start it (`containerService: refuse`), ask the person whether to start it now. On yes,
// start it and run the same call once more; on no, or when the start fails, the refusal stands.
// Nothing here changes the policy: it runs what the person would type in a terminal, after they
// said yes.
import type { EngineInterface, Register } from 'claude-code'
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

/** Where Apple's installer and Homebrew put `container`, the only places it is taken from: `PLACES` of `crates/core/src/program.rs`. */
export const PLACES = ['/usr/local/bin/container', '/opt/homebrew/bin/container']

/** The arguments of the start: the person was told about the kernel, so a missing one is installed. */
export const START_ARGS = ['system', 'start', '--enable-kernel-install']

/** `container` with a valid signature, from the first of `PLACES` that has one, or why there is none to start. */
async function container($: EngineInterface): Promise<{ program: string } | { why: string }> {
  try {
    let program: string | undefined
    for (const place of PLACES) {
      // As the core takes it: a file that can run, or a link to one.
      const { exitCode } = await $.process.run(['/bin/test', '-f', place, '-a', '-x', place], { timeoutMs: 10_000 })
      if (exitCode !== 0) continue
      program = place
      break
    }
    if (!program) return { why: `there is no container at ${PLACES.join(' or ')}: install it with Apple's installer or Homebrew` }
    const check = ['/usr/bin/codesign', '--verify', '--strict', program]
    const { exitCode } = await $.process.run(check, { timeoutMs: 10_000 })
    if (exitCode === 0) return { program }
    if (exitCode === 1) return { why: `the signature of ${program} is not valid: install it again with Apple's installer or Homebrew` }
  } catch {
    // Said below.
  }
  return { why: 'the signature of container could not be found valid' }
}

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

    const found = await container($)
    if ('why' in found) {
      $.ui.toast(`container system start: ${found.why}`)
      return first
    }
    const started = await $.process.run([found.program, ...START_ARGS], { timeoutMs: 600_000 })
    if (started.exitCode !== 0) {
      const said = (started.stderr || started.stdout).trim().slice(0, 200)
      $.ui.toast(`container system start failed (exit ${started.exitCode})${said ? `: ${said}` : ''}`)
      return first
    }
    return next(e)
  })
}
