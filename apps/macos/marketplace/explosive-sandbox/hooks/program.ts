// SPDX-License-Identifier: Apache-2.0
//
// The app's executable, which is the command line under this name. This plugin lives in the app's bundle, so the executable has one
// place, and no other is ever started: none from the PATH, a setting or the environment.
import type { EngineInterface } from 'claude-code'

/** From `Contents/Resources/marketplace/explosive-sandbox` to `Contents/MacOS`. */
export function program($: EngineInterface): string {
  return `${$.plugin.root}/../../../MacOS/explosive-sandbox`
}

/** What is said when the program cannot be started. */
export const GONE = 'The Explosive Sandbox app is not where it was. Open it: it connects this plugin again.'

/** What is said when it can, and gave no answer. */
export const SILENT = 'The Explosive Sandbox program ended without an answer. Call again; sandbox_status shows the runs that are recorded.'

/** How long a command that only reads has. */
export const READ_MS = 10_000

/** Why a call of the program came to nothing: the app is gone only when a program that does nothing cannot be started either. */
export async function whyNothing($: EngineInterface): Promise<string> {
  try {
    await $.process.run([program($), '--version'], { timeoutMs: READ_MS })
    return SILENT
  } catch (e) {
    // One that was too slow was there.
    return /timed? ?out/i.test(String(e)) ? SILENT : GONE
  }
}

/** The JSON the program prints for `args`, or nothing when it cannot be started or prints none. Any exit code will do. */
export async function read($: EngineInterface, args: string[], stdin?: string): Promise<any> {
  try {
    return JSON.parse((await $.process.run([program($), ...args], { stdin, timeoutMs: READ_MS })).stdout)
  } catch {
    return undefined
  }
}

/** What `tools` prints: the tools to register, and the folders to look at for changes. The app says both, for its own version. */
export type Offer = {
  tools: { name: string; description?: string; inputSchema?: Record<string, unknown> }[]
  watch: string[]
}

export async function offer($: EngineInterface): Promise<Offer | undefined> {
  const said = await read($, ['tools'])
  return Array.isArray(said?.tools) && Array.isArray(said.watch) ? said : undefined
}
