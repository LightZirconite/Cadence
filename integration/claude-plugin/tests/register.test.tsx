// Run with `claude plugin test integration/claude-plugin` (the engine plays the host; every call
// beneath the plugin is answered here, so `cld` itself is faked at the `process.run` level).
import { expect, mock, test } from 'claude-code/testing'
import type { On } from 'claude-code'

const NOW = 1_794_500_000_000 // 2026-11-12, inside the fixture window below
const WEEK_START = 1_794_000_000
const WEEK_END = WEEK_START + 7 * 86400

const DASH = {
  schema: 1,
  lang: 'fr',
  generated_at: Math.floor(NOW / 1000) - 30,
  engine: {
    meters: [
      {
        key: 'weekly_all',
        label: 'Hebdo · tous modèles',
        window_start: WEEK_START,
        window_end: WEEK_END,
        used_pct: 33,
        used_pct_est: 34.2,
        forecast: { p10: 70, p50: 91, p90: 104, p_hit: 0.55, hit_ts_p50: WEEK_END - 20_000 },
        pace: { target_pct: 95 },
        series: {
          actual: [
            [WEEK_START, 0],
            [WEEK_START + 86400, 20],
            [WEEK_START + 2 * 86400, 34],
          ],
          ideal: [
            [WEEK_START, 0],
            [WEEK_END, 95],
          ],
          fan: [
            [WEEK_START + 2 * 86400, 34, 34, 34],
            [WEEK_END, 70, 91, 104],
          ],
        },
      },
      { key: 'weekly_scoped:fable', label: 'Hebdo · Fable', window_start: WEEK_START, window_end: WEEK_END, used_pct: 61, forecast: { p10: 80, p50: 97, p90: 120, p_hit: 0.7 } },
    ],
    advice: { tone: 'danger', title: 'Fable va saturer', body: 'Rythme trop élevé.', actions: ['Passer en Opus', 'Réduire les agents'] },
    resets: { headline: 'Reset Fable à garder pour quand Fable atteint 100 %' },
    modes: {
      rows: [
        { label: 'Fable · max', mode: 'fable:max', verdict: 'no', hours_affordable: 2 },
        { label: 'Opus · high', mode: 'opus:high', verdict: 'ok', hours_affordable: 31.4 },
        { label: 'Sonnet · high', mode: 'sonnet:high', verdict: 'ok', hours_affordable: 80 },
      ],
    },
  },
  live: { sessions: [{ title: 'Miam', mode: 'fable:max', agents: 4, pts_per_h: 3.25 }] },
}

type Call = { argv: readonly string[]; stdin?: string }

// Answers the host side of the plugin: clock, env, process, usage, mcp. Returns the recorders.
function host(on: On, opts: { windows?: boolean; cld?: 'ok' | 'missing'; lang?: 'fr' | 'en'; nested?: boolean } = {}) {
  const lang = opts.lang ?? 'fr'
  const clock = mock.clock(on, { now: NOW })
  mock.env(on, { CLAUDE_CODE_ENTRYPOINT: 'claude-desktop', HOME: '/h', CLD_HELP_STATE_DIR: '/state', CADENCE_LANG: lang, ...(opts.nested ? { CLAUDE_CODE_CHILD_SESSION: '1' } : {}) })
  const calls: Call[] = []
  const mcp = { n: 0 }
  const meter = { pct: 32.4 }
  on('command.register', () => ({ value: { command: 'quota' } }))
  on('ui.open', () => ({ value: { isPlaced: true } }))
  on('ui.toast', () => ({ value: undefined }))
  on('session.start', (_, e) => ({ cwd: e.cwd }))
  on('turn.complete', () => ({ text: '' }))
  on('session.id', () => ({ value: 'sess-1' }))
  on('session.model', () => ({ value: 'claude-fable-5-2' }))
  on('session.usage', () => ({
    value: {
      startedAt: NOW - 3_600_000,
      context: { window: 1_000_000 },
      rateLimits: [{ kind: 'seven_day', percentUsed: meter.pct, resetsAt: '2026-11-19T20:00:00Z' }],
    },
  }))
  on('mcp.call', () => {
    mcp.n += 1
    if (!opts.windows) throw new Error('no such server')
    const body = { plan: { windows: [{ label: 'Weekly - Fable', percentUsed: 61, resetsAt: '2026-11-19T20:00:00.813Z' }, { label: 'Weekly - all models', percentUsed: 32 }], extraUsage: { enabled: false } } }
    return { value: { isError: false, content: [{ type: 'text', text: JSON.stringify(body) }] } }
  })
  on('fs.read', () => ({ value: JSON.stringify({ ...DASH, lang }) }))
  on('process.run', (_, e) => {
    const stdin = (e as { init?: { stdin?: string } }).init?.stdin
    calls.push({ argv: e.argv, ...(stdin !== undefined ? { stdin } : {}) })
    if (opts.cld === 'missing') return { value: { exitCode: 127, stdout: '', stderr: 'cld introuvable', isStdoutTruncated: false, isStderrTruncated: false } }
    const sub = e.argv.slice(2).join(' ')
    const out = sub === 'report --format md' ? '**Cadence** semaine 34 % → 91 %\n' : sub === 'api dashboard' ? JSON.stringify({ ...DASH, lang }) : ''
    return { value: { exitCode: 0, stdout: out, stderr: '', isStdoutTruncated: false, isStderrTruncated: false } }
  })
  return { clock, calls, mcp, meter, ingests: () => calls.filter(c => c.argv[2] === 'ingest-usage') }
}

const START = { cwd: '/', surface: 'desktop', isInteractive: true } as const
const turn = { answer: '', durationMs: 1, isAborted: false, turnId: 't', reason: 'answer' } as const
const QUOTA = { command: 'quota', args: '', origin: { kind: 'composer' }, presentation: { isFullscreen: true, columns: 100 } } as const

test('the feeder pushes the meters and the labelled windows, then skips an identical reading', async ($, on) => {
  const h = host(on, { windows: true })
  await $.session.start(START)
  await h.clock.settle()

  expect(h.ingests().length).toBe(1)
  const sent = JSON.parse(h.ingests()[0]?.stdin ?? '{}')
  expect(sent.v).toBe(1)
  expect(sent.source).toBe('mod')
  expect(sent.session_id).toBe('sess-1')
  expect(sent.entrypoint).toBe('claude-desktop')
  expect(sent.model).toBe('claude-fable-5-2')
  expect(sent.rate_limits).toEqual([{ kind: 'seven_day', percent_used: 32.4, resets_at: '2026-11-19T20:00:00Z' }])
  expect(sent.windows[0]).toEqual({ label: 'Weekly · Fable', percent_used: 61, resets_at: '2026-11-19T20:00:00.813Z' })
  expect(sent.extra_usage_enabled).toBe(false)
  expect(sent.idle).toBe(true) // sent at session start: no response of this session yet
  expect(h.ingests()[0]?.argv.slice(0, 2)).toEqual(['sh', expect.stringContaining('/scripts/cld.sh')])

  await h.clock.advance(20_000)
  await $.turn.complete(turn)
  await h.clock.settle()
  expect(h.ingests().length).toBe(1) // nothing changed

  h.meter.pct = 33.1
  await $.turn.complete(turn) // too soon after the previous attempt: coalesced into a trailing push
  await h.clock.settle()
  expect(h.ingests().length).toBe(1)
  await h.clock.advance(16_000)
  await h.clock.settle()
  expect(h.ingests().length).toBe(2) // the reading moved
  expect(JSON.parse(h.ingests()[1]?.stdin ?? '{}').rate_limits[0].percent_used).toBe(33.1)
  expect(JSON.parse(h.ingests()[1]?.stdin ?? '{}').idle).toBeUndefined() // a turn just ended: a fresh reading

  await h.clock.advance(20_000)
  await $.turn.complete(turn)
  await h.clock.settle()
  expect(h.ingests().length).toBe(2) // identical again
  await h.clock.advance(900_000)
  await h.clock.settle()
  expect(h.ingests().length).toBeGreaterThanOrEqual(3) // heartbeat of the 5-minute timer
})

test('a session started from another one is a terminal session, whatever entrypoint it inherits', async ($, on) => {
  const h = host(on, { nested: true })
  await $.session.start(START)
  await h.clock.settle()
  expect(h.ingests().length).toBe(1)
  expect(JSON.parse(h.ingests()[0]?.stdin ?? '{}').entrypoint).toBe('cli') // the env says claude-desktop
})

test('a host tool that is not ready at session start is retried, and the Fable window then arrives', async ($, on) => {
  const opts: { windows: boolean } = { windows: false }
  const h = host(on, opts)
  await $.session.start(START)
  await h.clock.settle()
  expect(h.mcp.n).toBe(1)
  expect(h.ingests().length).toBe(1) // the plain rate limits still went through
  const first = JSON.parse(h.ingests()[0]?.stdin ?? '{}')
  expect(first.windows).toBeUndefined()
  expect(first.windows_probe).toBe('error')
  expect(typeof first.windows_error).toBe('string') // a short reason for `cld doctor`
  expect(first.windows_error.length).toBeGreaterThan(0)
  expect(first.windows_error.length).toBeLessThanOrEqual(80)

  // inside the first delay (30 s): not probed again
  await h.clock.advance(20_000)
  await $.turn.complete(turn)
  await h.clock.settle()
  expect(h.mcp.n).toBe(1)

  // the host tool is up now: the next turn after the delay gets the labelled windows
  opts.windows = true
  await h.clock.advance(20_000)
  await $.turn.complete(turn)
  await h.clock.settle()
  expect(h.mcp.n).toBe(2)
  const last = JSON.parse(h.ingests().at(-1)?.stdin ?? '{}')
  expect(last.windows_probe).toBe('ok')
  expect(last.windows[0]).toEqual({ label: 'Weekly · Fable', percent_used: 61, resets_at: '2026-11-19T20:00:00.813Z' })
})

test('a host tool that never answers is probed a handful of times an hour, not at every turn', async ($, on) => {
  const h = host(on, { windows: false })
  await $.session.start(START)
  await h.clock.settle()
  for (let i = 0; i < 180; i++) {
    await h.clock.advance(20_000) // one hour of turns
    await $.turn.complete(turn)
    await h.clock.settle()
  }
  expect(h.mcp.n).toBeGreaterThanOrEqual(5) // 0 s, 30 s, 2 min 30, 7 min 30, then every 15 min
  expect(h.mcp.n).toBeLessThanOrEqual(8)
  expect(h.ingests().every(c => JSON.parse(c.stdin ?? '{}').windows === undefined)).toBe(true)
})

test('a burst of turns is coalesced', async ($, on) => {
  const h = host(on, { windows: true })
  await $.session.start(START)
  await h.clock.settle()
  const before = h.mcp.n
  for (let i = 0; i < 5; i++) await $.turn.complete(turn)
  await h.clock.settle()
  expect(h.mcp.n - before).toBeLessThanOrEqual(1)
})

test('/quota prints the report; with cld missing it prints one install line', async ($, on) => {
  const ok = host(on)
  await $.session.start(START)
  const r = await $.command.run(QUOTA)
  expect(JSON.stringify(r)).toContain('semaine 34 % → 91 %')
  expect(ok.calls.some(c => c.argv.slice(2).join(' ') === 'report --format md')).toBe(true)
})

test('/quota explains the install when cld is missing and nothing else is sent', async ($, on) => {
  const h = host(on, { cld: 'missing' })
  await $.session.start(START)
  await h.clock.settle()
  const r = await $.command.run(QUOTA)
  expect(JSON.stringify(r)).toContain('packaging/install.sh')
  expect(h.ingests().length).toBe(1) // the first attempt only; afterwards the plugin stays quiet
  await h.clock.advance(60_000)
  await $.turn.complete(turn)
  await h.clock.settle()
  expect(h.ingests().length).toBe(1)
})

for (const surface of ['terminal', 'desktop', 'vscode', 'mobile'] as const) {
  test(`the pane shows meters, advice, modes and sessions on ${surface}`, async ($, on) => {
    host(on, { windows: true })
    await $.session.start({ ...START, surface })
    const ui = await $.ui.mount({
      plugin: 'cld-help',
      surface,
      component: 'Pane',
      requestId: 'cld-help',
      props: { title: 'Cadence', isFocused: false, bodyColumns: 60, placement: 'dock', scroll: { offset: 0, bodyRows: 30 }, view: {} },
    })
    expect((await ui.find({ type: 'Text', text: /Hebdo · tous modèles/ }))?.text).toContain('Hebdo')
    expect(await ui.find({ type: 'Text', text: /34 % → 91 %/ })).toBeDefined()
    expect(await ui.find({ type: 'Text', text: /Fable va saturer/ })).toBeDefined()
    expect(await ui.find({ type: 'Text', text: /Reset Fable à garder/ })).toBeDefined()
    expect(await ui.find({ type: 'Text', text: /Opus · high/ })).toBeDefined()
    expect(await ui.find({ type: 'Text', text: /Miam/ })).toBeDefined()
    expect(await ui.find({ type: 'Text', text: /Fable · max/ })).toBeUndefined() // verdict "no" is not offered
    const svg = await ui.find({ type: 'Svg' })
    if (surface === 'terminal') {
      expect(svg).toBeUndefined()
      expect(await ui.find({ type: 'Text', text: /[▁-█]{20}/ })).toBeDefined() // text chart instead
    } else {
      expect(String(svg?.props.source)).toMatch(/^<svg [^>]*viewBox="0 0 480 130"/)
      expect(String(svg?.props.source).length).toBeLessThan(131_072)
    }
    expect(await ui.find({ type: 'Button', key: 'open' })).toBeDefined()
    expect(await ui.find({ type: 'Button', key: 'refresh' })).toBeDefined()
    await ui.unmount()
  })
}

test('the prompt hint carries the compact reading and a warning on danger', async ($, on) => {
  const h = host(on, { windows: true })
  await $.session.start(START)
  await h.clock.settle()
  const ui = await $.ui.mount({
    plugin: 'cld-help',
    surface: 'desktop',
    component: 'PromptHint',
    props: { isDraft: false, isWorking: false, hint: 'engine hint' },
  })
  const button = await ui.find({ type: 'Button', key: 'cadence' })
  expect(button?.props.label).toMatch(/^⚠ [▁-█]{3} 34 % → 91 %$/)
  await ui.unmount()
})

test('with lang "en" the pane, the hint and /quota speak English', async ($, on) => {
  const h = host(on, { windows: true, lang: 'en' })
  await $.session.start(START)
  await h.clock.settle()
  const ui = await $.ui.mount({
    plugin: 'cld-help',
    surface: 'desktop',
    component: 'Pane',
    requestId: 'cld-help',
    props: { title: 'Cadence', isFocused: false, bodyColumns: 60, placement: 'dock', scroll: { offset: 0, bodyRows: 30 }, view: {} },
  })
  expect(await ui.find({ type: 'Text', text: /34% → 91%/ })).toBeDefined()
  expect(await ui.find({ type: 'Text', text: /range 80 to 120%/ })).toBeDefined()
  expect((await ui.find({ type: 'Button', key: 'open' }))?.props.label).toBe('Open Cadence')
  expect((await ui.find({ type: 'Button', key: 'refresh' }))?.props.label).toBe('Refresh')
  await ui.unmount()
  const hint = await $.ui.mount({
    plugin: 'cld-help',
    surface: 'desktop',
    component: 'PromptHint',
    props: { isDraft: false, isWorking: false, hint: 'engine hint' },
  })
  expect((await hint.find({ type: 'Button', key: 'cadence' }))?.props.label).toMatch(/^⚠ [▁-█]{3} 34% → 91%$/)
  await hint.unmount()
})

test('/quota explains the install in English when cld is missing and the language is English', async ($, on) => {
  const h = host(on, { cld: 'missing', lang: 'en' })
  await $.session.start(START)
  await h.clock.settle()
  const r = await $.command.run(QUOTA)
  expect(JSON.stringify(r)).toContain('was not found')
})
