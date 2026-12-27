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

/** How long a command that only reads has. */
export const READ_MS = 10_000

/** The JSON the program prints for `args`, or nothing when it cannot be started or prints none. Any exit code will do. */
export async function read($: EngineInterface, args: string[], stdin?: string): Promise<any> {
  try {
    return JSON.parse((await $.process.run([program($), ...args], { stdin, timeoutMs: READ_MS })).stdout)
  } catch {
    return undefined
  }
}

/** What `tools` prints: the tools to register, the folders to look at for changes, and where `container` is. The app says both, for its own version. */
export type Offer = {
  tools: { name: string; description?: string; inputSchema?: Record<string, unknown> }[]
  watch: string[]
  /** Where `container` is, by the same search the program makes and once its signature was found valid; null when there is none to start. */
  container?: string | null
  /** Why there is none. */
  noContainer?: string | null
}

export async function offer($: EngineInterface): Promise<Offer | undefined> {
  const said = await read($, ['tools'])
  return Array.isArray(said?.tools) && Array.isArray(said.watch) ? said : undefined
}
