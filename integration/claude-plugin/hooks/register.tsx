// Cadence (cld-help) mod: feeds the local quota tracker and shows its forecast inside Claude.
//
//  - Feeder: pushes the live rate limits (and, when the host exposes them, the labelled windows
//    such as "Weekly - Fable") to `cld ingest-usage`. Silent on every failure.
//  - /quota: prints `cld report --format md`. No model call.
//  - Prompt hint button: "▃▅█ 34 % → 91 %", opens the pane "Cadence".
//  - Pane: meters with projection, advice, affordable modes, live sessions, week chart.
//
// Nothing here reads credentials or calls a network endpoint: the only things this module talks to
// are `$.session.usage()`, the host MCP tool `get_usage` and the local `cld` binary.

import { atom, read, update } from 'claude-code'
import type { EngineInterface, McpToolResult, Register } from 'claude-code'
import type { MeterRow, ModeRow, SessionRow, Tone, View } from '../types'

const PANE = 'cld-help'
const PANE_TITLE = 'Cadence'
const FEED_EVERY_MS = 300_000 // spec: every 5 minutes while a session is open
const VIEW_EVERY_MS = 60_000 // spec: refresh every 60 s
const MIN_ATTEMPT_GAP_MS = 15_000 // a fleet of agents fires turn.complete many times a minute
const HEARTBEAT_MS = 600_000 // an unchanged reading is re-sent at most this often (keeps the sample fresh)
const MISSING_RECHECK_MS = 600_000
const FRESH_DASHBOARD_S = 240 // a dashboard.json younger than this is used as is

const view = atom({ plugin: 'cld-help', key: 'view' } as const, null)

// ---------------------------------------------------------------------------------------------
// Language. Every text shown here exists in French and English. The language is the `lang` of the
// dashboard JSON (what `cld` resolved from CADENCE_LANG, its config and the system locale); until
// a dashboard has been read, the same environment variables are consulted. English by default,
// like `cld`.
// ---------------------------------------------------------------------------------------------

type Lang = 'fr' | 'en'
let lang: Lang = 'en'

function parseLang(raw: string | null | undefined): Lang | null {
  const code = (raw ?? '').trim().toLowerCase().split(/[_.\-@]/)[0]
  return code === 'fr' ? 'fr' : code === 'en' ? 'en' : null
}

/** CADENCE_LANG when it is fr or en, else the first non-empty of LC_ALL, LC_MESSAGES, LANG (French only when it is French). */
async function detectLang($: EngineInterface): Promise<Lang> {
  try {
    const explicit = parseLang(await $.env.get('CADENCE_LANG'))
    if (explicit) return explicit
    // One literal name per call: Claude Code refuses to load a module that computes the name of
    // a variable it reads (seen with 2.1.350), and the whole mod then goes silent.
    const v = (await $.env.get('LC_ALL')) || (await $.env.get('LC_MESSAGES')) || (await $.env.get('LANG'))
    if (v) return parseLang(v) === 'fr' ? 'fr' : 'en'
  } catch {
    /* keep the default */
  }
  return 'en'
}

const DAYS_BY_LANG: Record<Lang, string[]> = {
  fr: ['dimanche', 'lundi', 'mardi', 'mercredi', 'jeudi', 'vendredi', 'samedi'],
  en: ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'],
}

const STR = {
  fr: {
    installLine: 'Cadence : le programme « cld » est introuvable. Installez-le avec packaging/install.sh (dossier du projet CLD-HELP).',
    now: 'maintenant',
    day: 'j',
    quota: 'Quota',
    session: 'Session',
    commandDescription: 'Quota Claude : mesures, prévision et conseil (local, sans appel au modèle)',
    reportUnavailable: 'Cadence : rapport indisponible (voir « cld doctor »).',
    unknownError: 'erreur inconnue',
    usageError: 'get_usage a répondu par une erreur',
    openApp: 'Ouvrir Cadence',
    refresh: 'Rafraîchir',
    loading: "Chargement des mesures… Si rien n'apparaît, lancez « cld doctor » dans un terminal.",
    staleData: (min: number) => `données d'il y a ${min} min`,
    upToDate: 'à jour',
    noMeter: "Aucune mesure de quota pour l'instant.",
    estimated: ' (estimé)',
    oldReading: ' (mesure ancienne)',
    range: (lo: number, hi: number) => `fourchette ${lo} à ${hi} %`,
    resetIn: (d: string) => ` · reset dans ${d}`,
    hit: (when: string, risk: number) => `100 % atteint ${when} (${risk} % de risque d'être bloqué)`,
    full: (when: string) => `100 % atteint ${when}, juste avant le reset`,
    tightModes: 'Modes à la limite',
    possibleModes: 'Modes possibles',
    ofSession: 'de session',
    running: 'En cours',
    week: 'Semaine',
    agents: (n: number) => ` · ${n} agents`,
    chartAlt: 'Courbe de la semaine : mesure, rythme idéal et projection',
  },
  en: {
    installLine: 'Cadence: the "cld" program was not found. Install it with packaging/install.sh (in the Cadence project folder).',
    now: 'now',
    day: 'd',
    quota: 'Quota',
    session: 'Session',
    commandDescription: 'Claude quota: readings, forecast and advice (local, no model call)',
    reportUnavailable: 'Cadence: report unavailable (see "cld doctor").',
    unknownError: 'unknown error',
    usageError: 'get_usage returned an error',
    openApp: 'Open Cadence',
    refresh: 'Refresh',
    loading: 'Loading readings… If nothing shows up, run "cld doctor" in a terminal.',
    staleData: (min: number) => `data from ${min} min ago`,
    upToDate: 'up to date',
    noMeter: 'No quota reading yet.',
    estimated: ' (estimated)',
    oldReading: ' (old reading)',
    range: (lo: number, hi: number) => `range ${lo} to ${hi}%`,
    resetIn: (d: string) => ` · resets in ${d}`,
    hit: (when: string, risk: number) => `100% reached ${when} (${risk}% risk of being blocked)`,
    full: (when: string) => `100% reached ${when}, right before the reset`,
    tightModes: 'Modes at the limit',
    possibleModes: 'Possible modes',
    ofSession: 'of session',
    running: 'Running',
    week: 'Week',
    agents: (n: number) => ` · ${n} agents`,
    chartAlt: 'Week curve: reading, ideal pace and forecast',
  },
}
const str = () => STR[lang]
const pct = (v: number): string => (lang === 'fr' ? `${v} %` : `${v}%`)

// ---------------------------------------------------------------------------------------------
// Shapes of the dashboard JSON we read (docs/spec/contract.md section 6). Every field is optional:
// the reader never trusts the producer.
// ---------------------------------------------------------------------------------------------

type Num = number | null | undefined
type Dash = {
  lang?: string
  generated_at?: Num
  engine?: {
    meters?: EngMeter[]
    advice?: { tone?: string; title?: string; body?: string; actions?: string[] }
    resets?: { headline?: string }
    modes?: { rows?: EngMode[] }
  }
  live?: { sessions?: LiveSession[] }
  collector?: { problems?: { title?: string }[] }
}
type EngMeter = {
  key?: string
  label?: string
  window_start?: Num
  window_end?: Num
  used_pct?: Num
  used_pct_est?: Num
  estimated?: boolean
  stale?: boolean
  forecast?: { p10?: Num; p50?: Num; p90?: Num; p_hit?: Num; p_block?: Num; outcome?: string; hit_ts_p50?: Num }
  pace?: { target_pct?: Num }
  series?: { actual?: number[][]; ideal?: number[][]; fan?: number[][] }
}
type EngMode = { label?: string; mode?: string; verdict?: string; hours_affordable?: Num }
type LiveSession = { title?: string; project?: string; mode?: string; agents?: Num; pts_per_h?: Num }

// ---------------------------------------------------------------------------------------------
// Pure helpers (formatting, view model, charts)
// ---------------------------------------------------------------------------------------------

const num = (v: Num, fallback = 0): number => (typeof v === 'number' && Number.isFinite(v) ? v : fallback)
const clamp = (v: number, lo: number, hi: number): number => Math.min(hi, Math.max(lo, v))
const num1 = (v: number): string => (lang === 'fr' ? v.toFixed(1).replace('.', ',') : v.toFixed(1))
const BARS = '▁▂▃▄▅▆▇█'

function bar(pct: number, width = 20): string {
  const filled = Math.round((clamp(pct, 0, 100) / 100) * width)
  return '▰'.repeat(filled) + '▱'.repeat(width - filled)
}

function glyph(pct: number): string {
  return BARS.charAt(Math.min(BARS.length - 1, Math.floor((clamp(pct, 0, 100) / 100) * BARS.length)))
}

function duration(seconds: number): string {
  if (!(seconds > 0)) return str().now
  const d = Math.floor(seconds / 86400)
  const h = Math.floor((seconds % 86400) / 3600)
  const m = Math.floor((seconds % 3600) / 60)
  if (d > 0) return `${d} ${str().day} ${h} h`
  if (h > 0) return lang === 'fr' ? `${h} h ${String(m).padStart(2, '0')}` : `${h} h ${m} min`
  return `${Math.max(1, m)} min`
}

function whenText(ts: number): string {
  const date = new Date(ts * 1000)
  const day = DAYS_BY_LANG[lang][date.getDay()] ?? ''
  if (lang === 'fr') return `${day} vers ${date.getHours()} h`
  const h = date.getHours()
  return `${day} around ${h % 12 === 0 ? 12 : h % 12} ${h < 12 ? 'am' : 'pm'}`
}

function toneOf(raw: string | undefined): Tone {
  return raw === 'danger' || raw === 'warn' || raw === 'opportunity' || raw === 'ok' || raw === 'info' ? raw : 'unknown'
}

/** Value of a [ts, v, ...] series at time t (linear, clamped at both ends); column picks v. */
function at(points: number[][], t: number, column = 1): number | null {
  if (points.length === 0) return null
  const first = points[0]
  const last = points[points.length - 1]
  if (!first || !last) return null
  if (t <= num(first[0])) return num(first[column])
  if (t >= num(last[0])) return num(last[column])
  for (let i = 1; i < points.length; i++) {
    const b = points[i]
    const a = points[i - 1]
    if (!a || !b) continue
    if (t <= num(b[0])) {
      const span = num(b[0]) - num(a[0])
      const f = span > 0 ? (t - num(a[0])) / span : 0
      return num(a[column]) + (num(b[column]) - num(a[column])) * f
    }
  }
  return null
}

function sparkline(m: EngMeter, nowS: number, width = 48): { done: string; ahead: string } | null {
  const t0 = num(m.window_start)
  const t1 = num(m.window_end)
  const actual = m.series?.actual ?? []
  const fan = m.series?.fan ?? []
  if (!(t1 > t0) || (actual.length === 0 && fan.length === 0)) return null
  let done = ''
  let ahead = ''
  for (let i = 0; i < width; i++) {
    const t = t0 + ((i + 0.5) / width) * (t1 - t0)
    if (t <= nowS) {
      const v = at(actual, t) ?? 0
      done += glyph(v)
    } else {
      const v = at(fan, t, 2) ?? at(actual, nowS) ?? 0
      ahead += glyph(v)
    }
  }
  return { done, ahead }
}

/** Week chart as an SVG document (for surfaces that draw `Svg`). Mid-tone colours work on dark and light panes. */
function chartSvg(m: EngMeter, nowS: number): string | null {
  const t0 = num(m.window_start)
  const t1 = num(m.window_end)
  const actual = m.series?.actual ?? []
  const ideal = m.series?.ideal ?? []
  const fan = m.series?.fan ?? []
  if (!(t1 > t0) || (actual.length === 0 && fan.length === 0)) return null
  const W = 480
  const H = 130
  const L = 30
  const R = 8
  const T = 8
  const B = 18
  const pw = W - L - R
  const ph = H - T - B
  const peak = fan.reduce((mx, p) => Math.max(mx, num(p[3])), 100)
  const yMax = clamp(Math.ceil(peak / 10) * 10, 100, 130)
  const X = (t: number): string => (L + (clamp(t, t0, t1) - t0) / (t1 - t0) * pw).toFixed(1)
  const Y = (v: number): string => (T + ph - (clamp(v, 0, yMax) / yMax) * ph).toFixed(1)
  const line = (pts: number[][], col: number): string => pts.map(p => `${X(num(p[0]))},${Y(num(p[col]))}`).join(' ')

  const out: string[] = []
  out.push(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${W} ${H}" width="${W}" height="${H}" font-family="sans-serif" font-size="9">`)
  for (const v of [0, 50, 100]) {
    out.push(`<line x1="${L}" x2="${W - R}" y1="${Y(v)}" y2="${Y(v)}" stroke="#8A8F98" stroke-opacity="0.35" stroke-width="1"/>`)
    out.push(`<text x="${L - 4}" y="${(Number(Y(v)) + 3).toFixed(1)}" text-anchor="end" fill="#8A8F98">${v}</text>`)
  }
  for (let day = 0, t = t0; t < t1 && day < 8; day++, t += 86400) {
    out.push(`<line x1="${X(t)}" x2="${X(t)}" y1="${T}" y2="${T + ph}" stroke="#8A8F98" stroke-opacity="0.18" stroke-width="1"/>`)
  }
  const target = num(m.pace?.target_pct, 0)
  if (target > 0 && target < 100) {
    out.push(`<line x1="${L}" x2="${W - R}" y1="${Y(target)}" y2="${Y(target)}" stroke="#E5A23C" stroke-width="1" stroke-dasharray="4 3"/>`)
  }
  if (ideal.length > 1) {
    out.push(`<polyline points="${line(ideal, 1)}" fill="none" stroke="#8A8F98" stroke-width="1.2" stroke-dasharray="3 3"/>`)
  }
  if (fan.length > 1) {
    const upper = fan.map(p => `${X(num(p[0]))},${Y(num(p[3]))}`)
    const lower = fan.map(p => `${X(num(p[0]))},${Y(num(p[1]))}`).reverse()
    out.push(`<polygon points="${[...upper, ...lower].join(' ')}" fill="#4F7CFF" fill-opacity="0.2" stroke="none"/>`)
    out.push(`<polyline points="${line(fan, 2)}" fill="none" stroke="#4F7CFF" stroke-width="1.4" stroke-dasharray="5 3"/>`)
  }
  if (actual.length > 1) {
    out.push(`<polyline points="${line(actual, 1)}" fill="none" stroke="#4F7CFF" stroke-width="2" stroke-linejoin="round"/>`)
  }
  const nowV = num(m.used_pct_est, num(m.used_pct))
  out.push(`<circle cx="${X(nowS)}" cy="${Y(nowV)}" r="3.2" fill="#4F7CFF"/>`)
  out.push('</svg>')
  const svg = out.join('')
  return svg.length <= 131_072 ? svg : null
}

function meterRow(m: EngMeter, nowS: number): MeterRow {
  const f = m.forecast ?? {}
  // Reaching 100 % right before the reset ("full") blocks nobody: only an earlier hit is a warning.
  const risk = num(f.p_block, num(f.p_hit))
  const full = f.outcome === 'full'
  const hit = f.hit_ts_p50
  return {
    key: m.key ?? '',
    label: m.label ?? m.key ?? str().quota,
    usedPct: num(m.used_pct_est, num(m.used_pct)),
    p10: num(f.p10),
    p50: num(f.p50),
    p90: num(f.p90),
    risk,
    full,
    resetIn: m.window_end ? duration(num(m.window_end) - nowS) : '',
    hitText: (full || risk >= 0.2) && typeof hit === 'number' ? whenText(hit) : null,
    estimated: m.estimated === true,
    stale: m.stale === true,
  }
}

function buildView(d: Dash, nowS: number): View {
  const meters = d.engine?.meters ?? []
  const primary = meters.find(m => m.key === 'weekly_all') ?? meters[0]
  const advice = d.engine?.advice
  const tone = toneOf(advice?.tone)
  let hint: View['hint'] = { glyphs: '', text: PANE_TITLE, tone }
  if (primary) {
    const row = meterRow(primary, nowS)
    const used = Math.round(row.usedPct)
    const end = Math.round(row.p50)
    hint = {
      glyphs: glyph(row.usedPct) + glyph((row.usedPct + row.p50) / 2) + glyph(row.p50),
      text: `${pct(used)} → ${pct(end)}`,
      tone,
    }
  }

  const rows = d.engine?.modes?.rows ?? []
  const ok = rows.filter(r => r.verdict === 'ok')
  const picked = ok.length > 0 ? ok : rows.filter(r => r.verdict === 'tight')
  const modes: ModeRow[] = picked.slice(0, 3).map(r => ({
    label: r.label ?? r.mode ?? '?',
    hours: `≈ ${Math.round(num(r.hours_affordable))} h`,
    verdict: r.verdict === 'tight' ? 'tight' : 'ok',
  }))

  const sessions: SessionRow[] = [...(d.live?.sessions ?? [])]
    .sort((a, b) => num(b.pts_per_h) - num(a.pts_per_h))
    .slice(0, 4)
    .map(s => ({
      title: s.title || s.project || str().session,
      mode: s.mode ?? '',
      ptsPerH: num(s.pts_per_h),
      agents: num(s.agents, 1),
    }))

  return {
    at: nowS,
    generatedAt: num(d.generated_at),
    hint,
    meters: meters.map(m => meterRow(m, nowS)),
    advice:
      advice && advice.title
        ? { tone, title: advice.title, body: advice.body ?? '', actions: (advice.actions ?? []).slice(0, 3) }
        : null,
    modes,
    modesAreTight: ok.length === 0 && modes.length > 0,
    resets: d.engine?.resets?.headline ?? '',
    sessions,
    svg: primary ? chartSvg(primary, nowS) : null,
    spark: primary ? sparkline(primary, nowS) : null,
    problems: (d.collector?.problems ?? []).map(p => p.title ?? '').filter(t => t !== '').slice(0, 2),
  }
}

function hintLabel(v: View | null, isMissing: boolean): string {
  if (isMissing) return `${PANE_TITLE} ?`
  if (!v || v.hint.glyphs === '') return PANE_TITLE
  return `${v.hint.tone === 'danger' ? '⚠ ' : ''}${v.hint.glyphs} ${v.hint.text}`
}

const TONE_COLOR: Record<Tone, string> = {
  danger: 'error',
  warn: 'warning',
  opportunity: 'suggestion',
  ok: 'success',
  info: 'inactive',
  unknown: 'inactive',
}

// ---------------------------------------------------------------------------------------------
// Side effects: cld, dashboard, feeder
// ---------------------------------------------------------------------------------------------

type Timer = { cancel: () => void }
type CldResult = { ok: boolean; code: number; out: string }
type Window = { label: string; percent_used: number; resets_at?: string }
/** Outcome of the last look at the host's labelled windows; `error` is a short reason for `cld doctor`. */
type Probe = { status: 'ok' | 'empty' | 'error' | 'waiting'; windows: Window[]; extra?: boolean; error?: string }
/** Wait before probing again after the n-th failure in a row: 30 s, 2 min, 5 min, then 15 min. */
const PROBE_BACKOFF_MS = [30_000, 120_000, 300_000, 900_000]

// Per-process state. A hot reload restarts it; nothing here has to survive.
let missing = false
let missingAt = 0
let missingNotified = false
let lastSig = ''
let lastPushAt = 0
let lastAttemptAt = 0
let pendingFeed: Timer | null = null
let pendingFresh = false
// The host tool behind the labelled windows ("Weekly · Fable") is often not connected yet when
// the session starts: a failure is retried, later and later, never given up for the session.
let probeFails = 0
let probeRetryAt = 0
let probeLast: Probe = { status: 'waiting', windows: [] }
let entrypoint = ''
let feedTimer: Timer | null = null
let viewTimer: Timer | null = null
let stateFile: string | null = null

function markMissing($: EngineInterface, now: number): void {
  missing = true
  missingAt = now
  if (!missingNotified) {
    missingNotified = true
    try {
      $.ui.toast(str().installLine)
    } catch {
      /* a toast is a courtesy */
    }
  }
}

/** Runs `cld` through scripts/cld.sh (~/.local/bin/cld first, then PATH). Never throws. */
async function cld($: EngineInterface, args: string[], timeoutMs: number, stdin?: string): Promise<CldResult> {
  try {
    const r = await $.process.run(['sh', `${$.plugin.root}/scripts/cld.sh`, ...args], {
      timeoutMs,
      ...(stdin !== undefined ? { stdin } : {}),
    })
    if (r.exitCode === 127) {
      markMissing($, await $.clock.now())
      return { ok: false, code: 127, out: '' }
    }
    missing = false
    return { ok: r.exitCode === 0, code: r.exitCode, out: r.stdout }
  } catch {
    return { ok: false, code: -1, out: '' }
  }
}

async function dashboardPath($: EngineInterface): Promise<string | null> {
  if (stateFile) return stateFile
  try {
    const override = await $.env.get('CLD_HELP_STATE_DIR')
    const xdg = await $.env.get('XDG_STATE_HOME')
    const home = await $.env.get('HOME')
    const dir = override || (xdg ? `${xdg}/cld-help` : home ? `${home}/.local/state/cld-help` : '')
    stateFile = dir ? `${dir}/dashboard.json` : null
  } catch {
    stateFile = null
  }
  return stateFile
}

function parseDash(text: string): Dash | null {
  try {
    const parsed: unknown = JSON.parse(text)
    if (parsed === null || typeof parsed !== 'object' || 'error' in parsed) return null
    const dash = parsed as Dash
    lang = parseLang(dash.lang) ?? lang
    return dash
  } catch {
    return null
  }
}

/** The dashboard: the file the daemon keeps fresh, else (or when forced) `cld api dashboard`. */
async function loadDashboard($: EngineInterface, force: boolean): Promise<Dash | null> {
  const nowS = Math.floor((await $.clock.now()) / 1000)
  let fromFile: Dash | null = null
  if (!force) {
    const path = await dashboardPath($)
    if (path) {
      try {
        fromFile = parseDash(await $.fs.read(path))
      } catch {
        fromFile = null
      }
      if (fromFile && nowS - num(fromFile.generated_at) <= FRESH_DASHBOARD_S) return fromFile
    }
  }
  if (missing && !force && (await $.clock.now()) - missingAt < MISSING_RECHECK_MS) return fromFile
  const r = await cld($, ['api', 'dashboard'], 20_000)
  const fresh = r.ok ? parseDash(r.out) : null
  return fresh ?? fromFile
}

async function loadView($: EngineInterface, force: boolean): Promise<View | null> {
  try {
    const d = await loadDashboard($, force)
    if (!d) return null
    const v = buildView(d, Math.floor((await $.clock.now()) / 1000))
    await update($, view, () => v)
    return v
  } catch {
    return null
  }
}

/** Labelled windows ("Weekly - Fable") from the host's get_usage tool; see docs/research/04, section 9. */
function parseWindows(r: McpToolResult): { windows: Window[]; extra?: boolean } {
  let data: unknown = r.structuredContent
  if (data === undefined || data === null) {
    for (const block of r.content) {
      const text = (block as { text?: unknown }).text
      if (block.type === 'text' && typeof text === 'string') {
        try {
          data = JSON.parse(text)
          break
        } catch {
          /* try the next block */
        }
      }
    }
  }
  const root = (data ?? {}) as { plan?: unknown; windows?: unknown; extraUsage?: unknown }
  const plan = (root.plan ?? root) as { windows?: unknown; extraUsage?: unknown }
  const list = Array.isArray(plan.windows) ? (plan.windows as unknown[]) : []
  const windows: Window[] = []
  for (const item of list) {
    const w = item as { label?: unknown; percentUsed?: unknown; resetsAt?: unknown }
    if (typeof w.label !== 'string' || typeof w.percentUsed !== 'number' || !Number.isFinite(w.percentUsed)) continue
    windows.push({
      // The host writes "Weekly - Fable"; the cld contract spells "Weekly · Fable".
      label: w.label.replace(/\s+[-–—]\s+/g, ' · '),
      percent_used: w.percentUsed,
      ...(typeof w.resetsAt === 'string' ? { resets_at: w.resetsAt } : {}),
    })
  }
  const extra = (plan.extraUsage ?? root.extraUsage) as { enabled?: unknown } | undefined
  return { windows, ...(typeof extra?.enabled === 'boolean' ? { extra: extra.enabled } : {}) }
}

/** A short, single-line reason (no path, no identifier longer than a word) for the diagnostics. */
function reasonOf(err: unknown): string {
  const text = err instanceof Error ? err.message : typeof err === 'string' ? err : str().unknownError
  return text.replace(/\s+/g, ' ').trim().slice(0, 80)
}

function errorText(r: McpToolResult): string {
  for (const block of r.content) {
    const text = (block as { text?: unknown }).text
    if (block.type === 'text' && typeof text === 'string' && text.trim() !== '') return text
  }
  return str().usageError
}

/**
 * Reads the labelled windows from the host. A failure is retried with a growing delay (the host
 * tool is usually not connected yet at `session.start`); between two tries the last windows are
 * not re-sent: a reading must never be older than the push that carries it.
 */
async function probeWindows($: EngineInterface, now: number): Promise<Probe> {
  if (now < probeRetryAt) return probeLast // the last failure, until its delay has passed
  try {
    const r = await $.mcp.call('ccd_session_mgmt', 'get_usage', {})
    if (r.isError) throw new Error(errorText(r))
    const parsed = parseWindows(r)
    probeFails = 0
    probeRetryAt = 0
    probeLast = { status: parsed.windows.length > 0 ? 'ok' : 'empty', ...parsed }
  } catch (err) {
    probeFails += 1
    const wait = PROBE_BACKOFF_MS[Math.min(probeFails, PROBE_BACKOFF_MS.length) - 1] ?? 900_000
    probeRetryAt = now + wait
    probeLast = { status: 'error', windows: [], error: reasonOf(err) }
  }
  return probeLast
}

function entrypointOf(surface: string | null): string {
  switch (surface) {
    case 'desktop':
      return 'claude-desktop'
    case 'vscode':
      return 'claude-vscode'
    case 'mobile':
      return 'claude-mobile'
    default:
      return 'cli'
  }
}

/**
 * Reads the live meters and pushes them to `cld ingest-usage` when something changed. Never throws.
 *
 * `fresh` says a response of this session has just arrived (a turn ended, the engine measured a
 * move). `$.session.usage()` only knows what the session's last response reported: on a timer
 * tick of an idle session that value can be hours old, so the push is flagged `idle` and `cld`
 * lets such a reading confirm the meter, never move it. The host's labelled windows are read
 * live and are not concerned.
 */
async function feed($: EngineInterface, fresh: boolean): Promise<void> {
  try {
    const now = await $.clock.now()
    if (missing && now - missingAt < MISSING_RECHECK_MS) return
    const sinceAttempt = now - lastAttemptAt
    if (sinceAttempt < MIN_ATTEMPT_GAP_MS) {
      pendingFresh = pendingFresh || fresh
      if (!pendingFeed) {
        pendingFeed = $.clock.after(MIN_ATTEMPT_GAP_MS - sinceAttempt + 200, () => {
          pendingFeed = null
          const wasFresh = pendingFresh
          pendingFresh = false
          void feed($, wasFresh)
        })
      }
      return
    }
    lastAttemptAt = now

    const usage = await $.session.usage()
    const rate_limits = usage.rateLimits
      .filter(r => Number.isFinite(r.percentUsed))
      .map(r => ({ kind: r.kind, percent_used: r.percentUsed, ...(r.resetsAt ? { resets_at: r.resetsAt } : {}) }))
    const labelled = await probeWindows($, now)
    if (rate_limits.length === 0 && labelled.windows.length === 0) return

    const body = {
      rate_limits,
      ...(labelled.windows.length > 0 ? { windows: labelled.windows } : {}),
      ...(labelled.extra !== undefined ? { extra_usage_enabled: labelled.extra } : {}),
      // why the labelled windows are (not) there: `cld doctor` reports it
      windows_probe: labelled.status,
      ...(labelled.error ? { windows_error: labelled.error } : {}),
    }
    const sig = JSON.stringify(body)
    if (sig === lastSig && now - lastPushAt < HEARTBEAT_MS) return

    const payload = {
      v: 1,
      source: 'mod',
      ts: Math.floor(now / 1000),
      session_id: await $.session.id(),
      entrypoint,
      model: await $.session.model(),
      ...(fresh ? {} : { idle: true }),
      ...body,
    }
    const r = await cld($, ['ingest-usage'], 5_000, JSON.stringify(payload))
    if (r.ok) {
      lastSig = sig
      lastPushAt = now
    }
  } catch {
    /* capture must never break a turn */
  }
}

async function openApp($: EngineInterface): Promise<void> {
  await cld($, ['open-app'], 10_000)
}

async function refreshNow($: EngineInterface): Promise<void> {
  await cld($, ['refresh'], 60_000)
  await loadView($, true)
}

// ---------------------------------------------------------------------------------------------
// Hooks
// ---------------------------------------------------------------------------------------------

export const register: Register = on => {
  on('session.start', async ($, e, next) => {
    try {
      missing = false
      lastSig = ''
      lastPushAt = 0
      lastAttemptAt = 0
      probeFails = 0
      probeRetryAt = 0
      probeLast = { status: 'waiting', windows: [] }
      stateFile = null
      lang = await detectLang($)
      pendingFeed?.cancel()
      pendingFeed = null
      pendingFresh = false
      // `claude` started from another session's shell inherits that session's entrypoint, not its
      // sign-in: it runs on the terminal's login, which may be another account. It counts as a
      // terminal session, whose meters `cld` leaves out by default.
      const nested = await $.env.get('CLAUDE_CODE_CHILD_SESSION')
      const fromEnv = await $.env.get('CLAUDE_CODE_ENTRYPOINT')
      entrypoint = nested ? 'cli' : fromEnv || entrypointOf(e.surface)
      await $.command.register({ name: 'quota', description: str().commandDescription })
      feedTimer?.cancel()
      viewTimer?.cancel()
      feedTimer = $.clock.every(FEED_EVERY_MS, () => void feed($, false))
      viewTimer = $.clock.every(VIEW_EVERY_MS, () => void loadView($, false))
      void feed($, false)
      void loadView($, false)
    } catch {
      /* the mod is a convenience; the session goes on */
    }
    return next(e)
  })

  on('session.end', async ($, e, next) => {
    feedTimer?.cancel()
    viewTimer?.cancel()
    pendingFeed?.cancel()
    feedTimer = null
    viewTimer = null
    pendingFeed = null
    return next(e)
  })

  on('turn.complete', async ($, e, next) => {
    void feed($, true)
    return next(e)
  })

  // The engine says when a rate-limit window moved a whole point: push then, not five minutes later.
  on('session.measure', async ($, e, next) => {
    if (e.changed.includes('rateLimits')) void feed($, true)
    return next(e)
  })

  on('command.run', { command: 'quota' }, async $ => {
    void loadView($, false)
    const r = await cld($, ['report', '--format', 'md'], 20_000)
    if (r.code === 127) return { text: str().installLine }
    const text = r.out.trim()
    return { text: r.ok && text !== '' ? text : str().reportUnavailable }
  })

  on('ui.render', { component: 'PromptHint' }, async ($, e, next) => {
    const line = await next(e)
    const { Box, Button } = $.ui.resolve(e)
    const v = await read($, view)
    return (
      <Box>
        <Box flexGrow={1}>{line}</Box>
        <Button
          key="cadence"
          plain
          dimColor={v === null}
          label={hintLabel(v, missing)}
          onPress={() => void $.ui.open({ id: PANE, title: PANE_TITLE })}
        />
      </Box>
    )
  })

  on('ui.render', { component: 'Pane', requestId: PANE }, async ($, e) => {
    const { Box, Text, Button } = $.ui.resolve(e)
    const v = await read($, view)
    const nowS = Math.floor(Date.now() / 1000)

    const buttons = (
      <Box marginTop={1} gap={2}>
        <Button key="open" variant="primary" label={str().openApp} onPress={() => void openApp($)} />
        <Button key="refresh" variant="secondary" label={str().refresh} onPress={() => void refreshNow($)} />
      </Box>
    )

    if (missing) {
      return (
        <Box flexDirection="column" paddingX={1}>
          <Text bold>{PANE_TITLE}</Text>
          <Text color="warning">{str().installLine}</Text>
          {buttons}
        </Box>
      )
    }
    if (v === null) {
      return (
        <Box flexDirection="column" paddingX={1}>
          <Text bold>{PANE_TITLE}</Text>
          <Text dimColor>{str().loading}</Text>
          {buttons}
        </Box>
      )
    }

    const ageMin = Math.floor((nowS - v.generatedAt) / 60)
    const old = v.generatedAt > 0 && ageMin >= 10
    const tone = v.advice ? TONE_COLOR[v.advice.tone] : 'inactive'

    return (
      <Box flexDirection="column" paddingX={1} gap={1}>
        <Box justifyContent="space-between">
          <Text bold>{PANE_TITLE}</Text>
          {old ? <Text color="warning">{str().staleData(ageMin)}</Text> : <Text dimColor>{str().upToDate}</Text>}
        </Box>

        {v.meters.length === 0 ? <Text dimColor>{str().noMeter}</Text> : null}
        {v.meters.map(m => (
          <Box key={m.key} flexDirection="column">
            <Text bold>
              {m.label}
              {m.estimated ? str().estimated : ''}
              {m.stale ? str().oldReading : ''}
            </Text>
            <Text>
              {bar(m.usedPct)} {pct(Math.round(m.usedPct))} → {pct(Math.round(m.p50))}
            </Text>
            <Text dimColor>
              {str().range(Math.round(m.p10), Math.round(m.p90))}{m.resetIn ? str().resetIn(m.resetIn) : ''}
            </Text>
            {m.hitText ? (
              <Text color={m.full ? 'success' : m.risk >= 0.5 ? 'error' : 'warning'}>
                {m.full ? str().full(m.hitText) : str().hit(m.hitText, Math.round(m.risk * 100))}
              </Text>
            ) : null}
          </Box>
        ))}

        {v.advice ? (
          <Box flexDirection="column">
            <Text bold color={tone}>
              {v.advice.title}
            </Text>
            {v.advice.body ? <Text>{v.advice.body}</Text> : null}
            {v.advice.actions.map(a => (
              <Text key={a}>• {a}</Text>
            ))}
          </Box>
        ) : null}

        {v.resets !== '' ? <Text dimColor>↻ {v.resets}</Text> : null}

        {v.modes.length > 0 ? (
          <Box flexDirection="column">
            <Text bold>{v.modesAreTight ? str().tightModes : str().possibleModes}</Text>
            {v.modes.map(m => (
              <Text key={m.label}>
                {m.label} <Text dimColor>{m.hours} {str().ofSession}</Text>
              </Text>
            ))}
          </Box>
        ) : null}

        {v.sessions.length > 0 ? (
          <Box flexDirection="column">
            <Text bold>{str().running}</Text>
            {v.sessions.map(s => (
              <Text key={`${s.title}|${s.mode}`}>
                {s.title} <Text dimColor>{s.mode}{s.agents > 1 ? str().agents(s.agents) : ''} · {num1(s.ptsPerH)} pts/h</Text>
              </Text>
            ))}
          </Box>
        ) : null}

        {e.surface === 'terminal' ? (
          v.spark ? (
            <Box flexDirection="column">
              <Text bold>{str().week}</Text>
              <Text>
                {v.spark.done}
                <Text dimColor>{v.spark.ahead}</Text>
              </Text>
            </Box>
          ) : null
        ) : v.svg ? (
          <Box flexDirection="column">
            <Text bold>{str().week}</Text>
            {renderSvg($, e, v.svg)}
          </Box>
        ) : null}

        {v.problems.map(p => (
          <Text key={p} color="warning">
            {p}
          </Text>
        ))}
        {buttons}
      </Box>
    )
  })
}

// `Svg` exists on every surface table except the terminal's.
function renderSvg($: EngineInterface, e: Parameters<EngineInterface['ui']['resolve']>[0], source: string) {
  const els = $.ui.resolve(e)
  if (!('Svg' in els)) return null
  const { Svg } = els
  return <Svg source={source} alt={str().chartAlt} />
}
