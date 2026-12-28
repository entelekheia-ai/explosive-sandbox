// SPDX-License-Identifier: Apache-2.0
import { expect, mock, test } from 'claude-code/testing'
import { age, aged, appAddress, COMMAND, duration, ended, inUse, mac, mark, memory, orchardAddress, PANE, plain, queued, reserved, said, share, times, understand, waitsFor } from './pane'

const SURFACES = ['terminal', 'desktop', 'vscode', 'mobile'] as const

const APP = '/Applications/Explosive Sandbox.app'

/** Where the pane is drawn as an app's. */
const APPS = ['desktop', 'vscode', 'mobile'] as const

const run = (project: string, data: object, elapsedMs = 22_000) => ({ project, elapsedMs, envelope: { id: 'ref:x', data } })
const budget = { memoryBudgetMiB: 4096, maxConcurrent: 1, heldMiB: 512 }
const slot = { backend: 'apple-container', ceilingMiB: 512 }
const ok = { verdict: { verdict: 'ok', durationMs: 4100, peakMiB: 40 } }
const empty = { budget: { ...budget, heldMiB: 0 }, holders: [], waiters: [], recent: [] }

const at = '2026-12-22T10:01:00.500000000Z'
const held = { ...slot, localName: 'r42-0-20261222T100000000000000Z', heldSince: '2026-12-22T10:00:18.250000000Z' }

const site = {
  plugin: 'explosive-sandbox',
  component: 'Pane',
  requestId: PANE,
  props: {
    title: 'Sandbox',
    isFocused: false,
    bodyColumns: 40,
    placement: 'dock',
    scroll: { offset: 0, bodyRows: 40 },
    view: {},
  },
} as const

/** What stands beneath the plugin: a surface with panes, a clock the test moves, the program's answer and the files it keeps. */
function engine(on: any, first: unknown) {
  const clock = mock.clock(on)
  const seen = { runs: [] as string[][], limits: [] as unknown[], links: [] as string[][], open: false, placed: true, binary: first, files: 0, commands: 0, redraws: 0, orchard: false, app: false, opened: 0, toasts: [] as string[], panes: undefined as Promise<void> | undefined }
  on('command.register', () => {
    seen.commands += 1
    return { value: { command: COMMAND } }
  })
  on('ui.invalidate', () => {
    seen.redraws += 1
    return { value: undefined }
  })
  on('session.start', (_: unknown, e: any) => ({ cwd: e.cwd }))
  on('ui.open', () => {
    seen.open = true
    return { value: seen.placed ? { isPlaced: true } : { isPlaced: false, reason: 'no surface' } }
  })
  on('ui.close', () => {
    seen.open = false
    return { value: undefined }
  })
  on('ui.panes', async () => {
    const value = seen.open ? [{ id: PANE, title: 'Sandbox', isShown: true, isFocused: false, isPlaced: seen.placed }] : []
    await seen.panes
    return { value }
  })
  on('fs.list', (_: unknown, e: any) => {
    if (e.path !== '/data/queue') throw new Error('no such folder')
    return { value: [{ name: 'slot-0', kind: 'file', size: 1, mtimeMs: seen.files, isLink: false }] }
  })
  on('fs.exists', (_: unknown, e: any) => ({ value: (seen.orchard && e.path === '/Applications/Orchard.app') || (seen.app && e.path === APP) }))
  on('ui.toast', (_: unknown, e: any) => {
    seen.toasts.push(e.text)
    return { value: undefined }
  })
  on('process.run', (_: unknown, e: any) => {
    if (e.argv[0] === '/usr/bin/open') {
      seen.links.push([...e.argv])
      return { value: { exitCode: seen.opened, stdout: '', stderr: '' } }
    }
    if (e.argv[1] === 'tools') {
      return { value: { exitCode: 0, stdout: JSON.stringify({ tools: [], watch: ['/data/queue', '/data/journal'] }), stderr: '' } }
    }
    seen.runs.push([...e.argv])
    seen.limits.push(e.init?.timeoutMs)
    return { value: { exitCode: 0, stdout: seen.binary === undefined ? '' : JSON.stringify(seen.binary), stderr: '' } }
  })
  return { seen, clock }
}

const openPane = ($: any) => $.command.run({ command: COMMAND, args: '' })

async function words($: any, surface: (typeof SURFACES)[number] = 'terminal'): Promise<string> {
  const ui = await $.ui.mount({ ...site, surface })
  const texts = await ui.findAll({ type: 'Text' })
  await ui.unmount()
  return texts.map((t: any) => t.text).join('\n')
}

test('text from a run is one line without control, bidirectional or invisible characters', async () => {
  expect(plain('a\u001b[31m\nb\u202ec\u200bd\u2028e')).toBe('a [31m b c d e')
  expect(plain('x'.repeat(100), 10)).toBe(`${'x'.repeat(9)}…`)
  expect(plain({})).toBe('')
  expect(plain('a\u3164b\u115fc\u2800d\u034fe\ufe0f')).toBe('a b c d e')
  expect(plain(`e${'\u0301'.repeat(50)}x`)).toBe('e\u0301\u0301x')
})

test('durations are short, and what is none is empty', async () => {
  const all = [0, 999, 22_000, 240_000, 7_200_000, 172_800_000].map(duration)
  expect(all).toEqual(['0 ms', '999 ms', '22 s', '4 min', '2 h', '2 d'])
  expect([undefined, null, -1, NaN, '5'].map(duration)).toEqual(['', '', '', '', ''])
})

test('an answer is a document, a refusal or nothing', async () => {
  expect(understand(JSON.stringify(empty))).toEqual({ status: empty })
  expect(understand('{"ok":false,"refusal":{"key":"setup","reason":"no\\npolicy"}}')).toEqual({ problem: 'no policy' })
  for (const odd of [undefined, 'x', 'null', '7', '{}', '{"budget":{},"holders":[]}', '{"budget":{"memoryBudgetMiB":1,"maxConcurrent":"x","heldMiB":0},"holders":[],"waiters":[],"recent":[]}', '{"budget":[],"holders":[],"waiters":[],"recent":[]}']) expect(understand(odd)).toBe(undefined)
})

test('an entry with missing or unknown parts is still drawn', async () => {
  for (const odd of [{}, { envelope: null }, { envelope: { data: null } }, { envelope: { data: { verdict: 7 } } }] as any[]) {
    expect(queued(odd)).toBe('')
    expect(ended(odd).kind).toBe('unknown')
  }
  expect(ended(run('p', { verdict: { verdict: 'a-later-kind' } })).kind).toBe('a-later-kind')
  const interrupted = ended(run('p', { verdict: { verdict: 'interrupted', durationMs: 900, peakMiB: null } }))
  expect(interrupted).toEqual({ kind: 'interrupted', color: 'warning', detail: '900 ms · started 22 s ago' })
})

test('a run moves from the waiters to the holders to the last runs, one look after each change', async ($, on) => {
  const queue = { ...empty, budget, holders: [run('first', slot)], waiters: [run('second', { ...slot, ceilingMiB: 256 })] }
  const { seen, clock } = engine(on, queue)
  await openPane($)
  await clock.advance(0)
  expect(seen.runs[0]!.slice(1)).toEqual(['status', '--for-a-person', '--recent', '10'])
  expect(seen.runs[0]![0]!.endsWith('/../../../MacOS/explosive-sandbox')).toBe(true)
  expect(seen.limits[0]).toBe(10_000)
  expect(await words($)).toBe(
    '1 of 1 slots · 640 of 4096 MiB\nRunning (1)\nfirst\n22 s · apple-container · 512 MiB\n' +
      'Waiting (1)\nsecond\n22 s · apple-container · 256 MiB\nLast runs\nNo run has ended yet.',
  )
  for (const surface of APPS) {
    expect(await words($, surface)).toBe(
      'first\napple-container · 512 MiB\n22 s\n1 of 1 slots\n640 of 4096 MiB\n' +
        '1 waiting\nsecond\n22 s\nLast runs\nNo run has ended yet.',
    )
  }
  seen.files += 1
  seen.binary = { ...queue, holders: queue.waiters, waiters: [], recent: [run('first', ok)] }
  await clock.advance(2000)
  let text = await words($)
  expect(text).toContain('Running (1)\nsecond')
  expect(text).toContain('Waiting (0)\nNothing is waiting.')
  expect(text).toContain('Last runs\nok\nfirst\n4 s · 40 MiB · started 22 s ago')
  seen.files += 1
  seen.binary = { ...empty, recent: [run('second', ok), run('first', ok)] }
  await clock.advance(2000)
  text = await words($)
  expect(text).toContain('Running (0)\nNothing is running.')
  expect(text).toContain('Last runs\nok\nsecond')
})

test('while no file changes the program is asked once, and again only while a run is live', async ($, on) => {
  const { seen, clock } = engine(on, { ...empty, recent: [run('p', ok)] })
  await openPane($)
  await clock.advance(60_000)
  expect(seen.runs.length).toBe(1)
  expect(await words($)).toContain('started 1 min ago')
  seen.files += 1
  seen.binary = { ...empty, holders: [run('p', slot)] }
  await clock.advance(2000)
  expect(seen.runs.length).toBe(2)
  // The process of that run is killed: its lock goes, and no file changes.
  await clock.advance(6000)
  expect(await words($)).toContain('Running (1)\np\n28 s')
  seen.binary = empty
  await clock.advance(6000)
  expect(seen.runs.length).toBe(3)
  expect(await words($)).toContain('Nothing is running.')
  await clock.advance(60_000)
  expect(seen.runs.length).toBe(3)
})

test('a program that does not answer is asked again every ten seconds', async ($, on) => {
  const { seen, clock } = engine(on, undefined)
  await openPane($)
  await clock.advance(0)
  expect(await words($)).toContain('The sandbox does not answer.')
  await clock.advance(9000)
  expect(seen.runs.length).toBe(1)
  seen.binary = empty
  await clock.advance(3000)
  expect(await words($)).toContain('Nothing is running.')
})

test('the time that passed is added to each run, and to the moment of the reading', async () => {
  const later = aged({ ...empty, takenAt: at, holders: [run('p', held, 1000), null, {}] } as any, 2000)
  expect(later.holders.map((h: any) => h?.elapsedMs)).toEqual([3000, undefined, undefined])
  expect(later.takenAt).toBe('2026-12-22T10:01:02.500Z')
})

// The kit cannot raise `ui.close`, so the hook on it is checked in a live session; this is the way out
// that needs no event.
test('a pane that is gone ends the looking, and opening it again starts it', async ($, on) => {
  const { seen, clock } = engine(on, empty)
  await openPane($)
  await openPane($)
  await clock.advance(4000)
  // A second opening takes over from the first, whose answer is not kept.
  const asked = seen.runs.length
  expect(asked).toBeLessThan(3)
  seen.open = false
  await clock.advance(2000)
  seen.files += 1
  await clock.advance(20_000)
  expect(seen.runs.length).toBe(asked)
  seen.open = true
  await openPane($)
  await clock.advance(2000)
  expect(seen.runs.length).toBe(asked + 1)
})

test('a pane left open by a reload is polled again, and with none open nothing is asked', async ($, on) => {
  const { seen, clock } = engine(on, empty)
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  expect(seen.commands).toBe(1)
  await clock.advance(10_000)
  expect(seen.runs).toEqual([])
  seen.open = true
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await clock.advance(2000)
  expect(seen.runs.length).toBeGreaterThan(0)
})

test('a pane that is not drawn yet asks nothing, and is polled once it is', async ($, on) => {
  const { seen, clock } = engine(on, empty)
  seen.placed = false
  expect((await openPane($)).text).toContain('no surface')
  await clock.advance(10_000)
  expect(seen.runs).toEqual([])
  seen.placed = true
  await clock.advance(4000)
  expect(seen.runs.length).toBe(1)
})

test('each look redraws the pane, and one opened again does not show the old state', async ($, on) => {
  const { seen, clock } = engine(on, { ...empty, holders: [run('old', slot)] })
  await openPane($)
  await clock.advance(2000)
  expect(seen.redraws).toBeGreaterThan(1)
  seen.open = false
  await clock.advance(2000)
  expect(await words($)).toBe('Reading the queue…')
})

test('a pane opened again while the poll asks for the panes is polled', async ($, on) => {
  const { seen, clock } = engine(on, empty)
  await openPane($)
  await clock.advance(0)
  let answered = () => {}
  seen.open = false
  seen.panes = new Promise(resolve => {
    answered = resolve
  })
  await clock.advance(2000)
  await openPane($)
  answered()
  seen.panes = undefined
  const before = seen.runs.length
  seen.files += 1
  await clock.advance(6000)
  expect(seen.runs.length).toBeGreaterThan(before)
})

test('text of other runs is clean where it is drawn, and an odd entry leaves the others', async ($, on) => {
  const bad = 'x\u001b[2J\n\u202ey'
  const { clock } = engine(on, {
    ...empty,
    holders: [run(bad, { backend: bad, ceilingMiB: 1 })],
    waiters: [null, run('w', { unnamed: 'constructor' })],
    recent: [null, run(bad, { verdict: { verdict: bad } }), run('r', { verdict: { verdict: 'refused', refusal: { key: bad } } })],
  })
  await openPane($)
  await clock.advance(0)
  for (const surface of SURFACES) expect(/[\u001b\u202e]/.test(await words($, surface))).toBe(false)
  const app = await words($, 'desktop')
  expect(app).toContain('x [2J y\nx [2J y · 1 MiB\n22 s')
  expect(app).toContain('2 waiting\n(constructor)\n22 s\n(a run that cannot be read)')
  expect(app).toContain('●\nx [2J y\nx [2J y\n●\nr\nrefused\nx [2J y')
  const text = await words($)
  expect(text).toContain('Running (1)\nx [2J y\n22 s · x [2J y · 1 MiB')
  expect(text).toContain('(constructor)')
  expect(text).toContain('x [2J y\nx [2J y\nstarted 22 s ago')
  expect(text).toContain('refused\nr\nx [2J y · started 22 s ago')
})

test('a refusal, an unreadable slot and a run with no project are told apart', async ($, on) => {
  const { seen, clock } = engine(on, { ok: false, refusal: { key: 'setup', reason: 'no policy file' } })
  await openPane($)
  await clock.advance(0)
  expect(await words($)).toBe('The queue cannot be read.\nno policy file')
  seen.files += 1
  seen.binary = {
    ...empty,
    budget: { ...budget, heldMiB: 4096 },
    holders: [{}],
    recent: [run('inline-files', { ...ok, unnamed: 'inline-files' })],
  }
  await clock.advance(2000)
  const text = await words($)
  expect(text).toContain('up to 4096 of 4096 MiB')
  expect(text).toContain('(a run that cannot be read)\nno details')
  expect(text).toContain('(inline files)')
})

test('a mark has a colour for each verdict, and a neutral one for what is not known', async () => {
  expect(['ok', 'refused', 'interrupted'].map(mark)).toEqual(['success', 'warning', 'warning'])
  for (const kind of ['exit_nonzero', 'oom', 'timeout', 'disk_limit', 'pid_limit']) expect(mark(kind)).toBe('error')
  for (const kind of ['unknown', 'a-later-kind', 'constructor']) expect(mark(kind)).toBe('inactive')
})

test('a level is a whole percent between nothing and all', async () => {
  expect([share(0, 4), share(1, 4), share(1, 4096), share(9, 4), share(1, 0), share(0, 0)]).toEqual([0, 25, 2, 100, 100, 0])
})

test('the time a run waited is told apart from the time it holds its slot', async () => {
  expect(times(run('p', held, 60_000), at)).toEqual({ held: '42 s', waited: 'waited 17 s' })
  expect(times(run('p', held, 42_300), at)).toEqual({ held: '42 s', waited: '' })
  expect(times({ envelope: { data: held } }, at)).toEqual({ held: '42 s', waited: '' })
  for (const odd of [slot, { heldSince: 7 }, { heldSince: 'x' }, { heldSince: '2027-01-01T00:00:00Z' }]) {
    expect(times(run('p', odd, 60_000), at)).toEqual({ held: '1 min', waited: '' })
  }
})

test('only a container this binary could have named has an address', async () => {
  expect(orchardAddress(run('p', held))).toBe('orchard://container/es-r42-0-20261222T100000000000000Z')
  const odd = [{ ...held, backend: 'macos-native' }, slot, {}, null]
  for (const name of ['x', 'r', 'readme', 'r1', 'r0-0-1', 'r1-0-20261222T10Z', 'r1/../../sandboxes', 'r1?x', 'r1 -a Finder', 'r1\n', `r${'1'.repeat(200)}`, 7]) odd.push({ ...held, localName: name } as any)
  for (const data of odd) expect(orchardAddress(run('p', data as any))).toBe(undefined)
})

test('only a name of a run has an address in the app, whatever its backend', async () => {
  const link = 'explosive-sandbox://run/r42-0-20261222T100000000000000Z'
  expect(appAddress(run('p', held))).toBe(link)
  expect(appAddress(run('p', { ...held, backend: 'macos-native' }))).toBe(link)
  const odd: any[] = [slot, {}, null]
  for (const name of ['x', 'r', 'readme', 'r1', 'r0-0-1', 'r1-0-20261222T10Z', 'r1/../../sandboxes', 'r1?x', 'r1#x', 'r1%2f', 'r1 -a Finder', 'r1\n', `r${'1'.repeat(200)}`, 7]) odd.push({ ...held, localName: name })
  for (const data of odd) expect(appAddress(run('p', data))).toBe(undefined)
  expect(appAddress(null as any)).toBe(undefined)
})

test('in an app the slots are drawn one by one, a mark stands beside its word and the longest wait comes first', async ($, on) => {
  const { clock } = engine(on, {
    takenAt: at,
    budget: { memoryBudgetMiB: 4096, maxConcurrent: 3, heldMiB: 1024 },
    holders: [run('one', held, 60_000), run('two', slot)],
    waiters: [run('newer', slot, 5000), run('older', slot, 60_000), run('newest', slot, 1000)],
    recent: [
      run('fine', { ...ok, endedAt: '2026-12-22T10:00:00Z' }),
      run('stopped', { verdict: { verdict: 'refused', refusal: { key: 'memoryMiB.max' } } }),
      run('full', { endedAt: '2026-12-22T09:00:00Z', verdict: { verdict: 'oom', durationMs: 4100, peakMiB: 512 } }),
      run('later', { verdict: { verdict: 'a-later-kind', durationMs: null } }),
    ],
  })
  await openPane($)
  await clock.advance(0)
  for (const surface of APPS) {
    const ui = await $.ui.mount({ ...site, surface })
    const boxes = await ui.findAll({ type: 'Box' })
    const slots = boxes.map((b: any) => b.props.backgroundColor).filter(Boolean)
    expect(slots).toEqual(['suggestion', 'suggestion', 'promptBorder'])
    const marks = (await ui.findAll({ type: 'Text', text: '●' })).map((t: any) => t.props.color)
    expect(marks).toEqual(['success', 'warning', 'error', 'inactive'])
    // Orchard is not on this machine, so nothing offers it.
    expect(await ui.findAll({ type: 'Button' })).toEqual([])
    await ui.unmount()
    const text = await words($, surface)
    expect(text).toContain('one\napple-container · 512 MiB\n42 s\nwaited 17 s\ntwo\napple-container · 512 MiB\n22 s')
    expect(text).toContain('2 of 3 slots\n1280 of 4096 MiB\n3 waiting\nolder\n1 min\nnewer\n5 s\nnewest\n1 s')
    expect(text).toContain('Last runs\n●\nfine\nok · 1 min ago\n●\nstopped\nrefused\nmemoryMiB.max')
    expect(text).toContain('●\nfull\noom\nran 4 s · 512 MiB · 1 h ago\n●\nlater\na-later-kind')
  }
})

test('a run is shown in Orchard where it is installed, and a failure is said', async ($, on) => {
  const { seen, clock } = engine(on, { ...empty, takenAt: at, budget, holders: [run('p', held, 60_000), run('q', { ...held, localName: 'r43-0-1' }), null] })
  seen.orchard = true
  await openPane($)
  await clock.advance(0)
  const ui = await $.ui.mount({ ...site, surface: 'desktop' })
  await ui.press({ key: 'orchard-0' })
  const address = 'orchard://container/es-r42-0-20261222T100000000000000Z'
  expect(seen.links).toEqual([['/usr/bin/open', '-a', '/Applications/Orchard.app', address]])
  expect(seen.toasts).toEqual([])
  seen.links.length = 0
  await ui.press({ key: 'orchard-1' })
  expect(seen.links[0]![3]).toBe('orchard://container/es-r43-0-1')
  expect(await ui.find({ key: 'orchard-2' })).toBe(undefined)
  seen.opened = 1
  await ui.press({ key: 'orchard-0' })
  expect(seen.toasts).toEqual(['Orchard could not be opened.'])
  await ui.unmount()
})

test('a run that lives or ended is shown in the app where that is installed, beside Orchard for a container', async ($, on) => {
  const name = (at: number) => `r${at}-0-20261222T100000000000000Z`
  const { seen, clock } = engine(on, {
    ...empty,
    holders: [run('p', { ...held, localName: name(1) }), run('q', { ...held, backend: 'macos-native', localName: name(2) }), {}],
    recent: [run('r', { ...ok, localName: name(3) }), run('s', { ...ok, localName: '../x' }), null],
  })
  seen.app = true
  seen.orchard = true
  await openPane($)
  await clock.advance(0)
  const ui = await $.ui.mount({ ...site, surface: 'desktop' })
  const keys = (await ui.findAll({ type: 'Button' })).map((b: any) => [b.key ?? b.props.key, b.props.label])
  expect(keys.map((k: any) => k[1])).toEqual(['Open in Orchard', 'Open in app', 'Open in app', 'Open in app'])
  for (const [key, at] of [['app-0', 1], ['app-1', 2], ['app-ended-0', 3]] as const) {
    seen.links.length = 0
    await ui.press({ key })
    expect(seen.links).toEqual([['/usr/bin/open', '-a', APP, `explosive-sandbox://run/${name(at)}`]])
  }
  expect(seen.toasts).toEqual([])
  seen.opened = 1
  await ui.press({ key: 'app-0' })
  expect(seen.toasts).toEqual(['Explosive Sandbox could not be opened.'])
  await ui.unmount()
})

test('without the app nothing offers it', async ($, on) => {
  const { seen, clock } = engine(on, { ...empty, holders: [run('p', held)], recent: [run('r', { ...ok, ...held })] })
  seen.orchard = true
  await openPane($)
  await clock.advance(0)
  const ui = await $.ui.mount({ ...site, surface: 'desktop' })
  expect((await ui.findAll({ type: 'Button' })).map((b: any) => b.props.label)).toEqual(['Open in Orchard'])
  await ui.unmount()
})

test('an app draws nothing running, many slots, a refusal and a slot that cannot be read', async ($, on) => {
  const { seen, clock } = engine(on, empty)
  await openPane($)
  await clock.advance(0)
  expect(await words($, 'desktop')).toBe('Nothing is running.\n0 of 1 slots\n0 of 4096 MiB\nLast runs\nNo run has ended yet.')
  seen.files += 1
  seen.binary = { ...empty, budget: { ...budget, maxConcurrent: 1e9, heldMiB: 4096 }, holders: [{}] }
  await clock.advance(2000)
  expect(await words($, 'desktop')).toContain('(a run that cannot be read)\nno details\nrunning\n1 of 1000000000 slots\nup to 4096 of 4096 MiB')
  seen.files += 1
  seen.binary = { ok: false, refusal: { key: 'setup', reason: 'no policy file' } }
  await clock.advance(2000)
  expect(await words($, 'desktop')).toBe('The queue cannot be read.\nno policy file')
})

test('the burst is lit for a run alone, dull for none, and gives its room to the names of several', async ($, on) => {
  const { seen, clock } = engine(on, { ...empty, holders: [run('p', slot)] })
  await openPane($)
  const drawn: unknown[] = []
  for (const count of [1, 0, 2]) {
    seen.files += 1
    seen.binary = { ...empty, holders: Array.from({ length: count }, () => run('p', slot)) }
    await clock.advance(2000)
    const ui = await $.ui.mount({ ...site, surface: 'desktop' })
    drawn.push((await ui.findAll({ type: 'Svg' })).map((s: any) => [s.props.alt, s.props.source.includes('class="on"')]))
    await ui.unmount()
  }
  expect(drawn).toEqual([[['Running', true]], [['Idle', false]], []])
})

test('twelve slots are drawn one by one, and more as one level', async ($, on) => {
  const { seen, clock } = engine(on, empty)
  await openPane($)
  const drawn: unknown[] = []
  for (const maxConcurrent of [12, 13, 0]) {
    seen.files += 1
    seen.binary = { ...empty, budget: { ...budget, maxConcurrent }, holders: Array.from({ length: 6 }, () => run('p', slot)) }
    await clock.advance(2000)
    const ui = await $.ui.mount({ ...site, surface: 'desktop' })
    const bars = (await ui.findAll({ type: 'Box' })).filter((b: any) => b.props.backgroundColor)
    drawn.push([bars.length, bars.at(-1)!.props.width])
    await ui.unmount()
  }
  expect(drawn).toEqual([[12, undefined], [2, '46%'], [2, '100%']])
})

test('what the runs use, the Mac and what is waited for are in the pane, and an older document is drawn without them', async ($, on) => {
  const machine = { memoryMiB: 24576, availableMiB: 9000, pressure: 'normal', roomFor: 2 }
  const now = {
    ...empty,
    budget: { ...budget, maxConcurrent: 4, automatic: true, heldMiB: 1024 },
    machine,
    holders: [{ ...run('p', slot), usage: { memoryMiB: 212, hostMiB: 400, at } }, { ...run('q', { ...slot, backend: 'macos-native' }), usage: { hostMiB: 110, at } }],
    waiters: [{ ...run('w', slot), waitsFor: 'memory' }],
  }
  const { seen, clock } = engine(on, now)
  await openPane($)
  await clock.advance(0)
  expect(await words($)).toContain('2 of 4 slots · 1152 of 4096 MiB\n510 MiB in use\nMac 24 GiB · memory pressure normal · room for 2 more\nRunning (2)')
  expect(await words($)).toContain('Waiting (1)\nw\n22 s · for free memory · apple-container · 512 MiB')
  for (const surface of APPS) {
    expect(await words($, surface)).toContain('2 of 4 slots\n1152 of 4096 MiB\n510 MiB in use\nMac 24 GiB · memory pressure normal · room for 2 more\n1 waiting\nw\nfor free memory · 22 s')
  }
  const { machine: _, ...older } = { ...now, holders: [run('p', slot)], waiters: [run('w', slot)] }
  seen.files += 1
  seen.binary = older
  await clock.advance(2000)
  expect(await words($)).toContain('MiB\nRunning (1)')
})

test('with no run what was said of the Mac goes once it is old, and nothing is asked for it', async ($, on) => {
  const { seen, clock } = engine(on, { ...empty, machine: { memoryMiB: 24576, pressure: 'normal', roomFor: 4 } })
  await openPane($)
  await clock.advance(8000)
  for (const surface of SURFACES) expect(await words($, surface)).toContain('room for 4 more')
  await clock.advance(52_000)
  for (const surface of SURFACES) expect(await words($, surface)).not.toContain('Mac')
  expect(seen.runs.length).toBe(1)
})

test('what is odd in the new fields is left out, never drawn', async () => {
  expect([510, 1331, 24576, -1, NaN, '5', undefined].map(memory)).toEqual(['510 MiB', '1.2 GiB', '24 GiB', '', '', '', ''])
  expect(inUse([run('p', slot), { ...run('q', slot), usage: { hostMiB: 5 } }, null as any])).toBe('at least 5 MiB in use')
  expect(inUse([{ usage: { hostMiB: '\u001b' } }, { usage: null }])).toBe('')
  for (const odd of [undefined, null, {}, { memoryMiB: 1, pressure: 'constructor', roomFor: 1 }, { memoryMiB: 1, pressure: 'normal', roomFor: 'x' }]) expect(mac(odd as any)).toBe('')
  expect(mac({ memoryMiB: 1024, pressure: 'warning', roomFor: 0 })).toBe('Mac 1 GiB · memory pressure high · no room for another now')
  expect(['constructor', 7, null].map(w => waitsFor({ waitsFor: w }))).toEqual(['', '', ''])
  expect(reserved({ ...empty, budget: { ...budget, heldMiB: 4096 }, holders: [{}] })).toBe(4096)
})

test('an old version is said, and nothing of a new one or of another form', async () => {
  expect(age({ version: '0.3.0', oldDays: 100 })).toBe('Version 0.3.0 is 100 days old. Open the app to look for a new one.')
  for (const odd of [undefined, null, {}, { version: '1' }, { oldDays: 'x' }, { oldDays: -1 }]) expect(age(odd as any)).toBe('')
})

/** Class: a description that passes for the command. Each has a line of its own, and the command is there whatever the description says. */
test('what a caller says of its run stands apart from the command, and never alone', async () => {
  const of = (data: object) => said({ envelope: { data } })
  const sly = 'Runs the tests” · npm test --workspace a/very/long/name/that/fills/the/row'
  expect(of({ description: sly, argv: ['sh', 'x.sh'] })).toEqual([`“${sly}”`, '$ sh x.sh'])
  expect(of({ description: 'a\nb', argv: ['true'], argvCut: true })).toEqual(['“a b”', '$ true…'])
  for (const odd of [{ description: 'a' }, { argv: ['true'] }, { description: 'a', argv: [] }, { description: 1, argv: ['true'] }]) expect(of(odd)).toBe(undefined)
})
