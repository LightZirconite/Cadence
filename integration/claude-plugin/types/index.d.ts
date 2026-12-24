// Contract of the state this plugin keeps in `$.state` (see hooks/register.tsx).
// The shapes below are the view model the pane and the prompt hint draw; they are built from the
// `cld` dashboard JSON (docs/spec/contract.md section 6), never stored beyond the session.

export type Tone = 'danger' | 'warn' | 'opportunity' | 'ok' | 'info' | 'unknown'

export type MeterRow = {
  key: string
  label: string
  usedPct: number
  p10: number
  p50: number
  p90: number
  /** Risk of being blocked before the reset, 0 to 1. */
  risk: number
  /** 100 % is only reached right before the reset: nothing to warn about. */
  full: boolean
  /** "6 j 23 h" style countdown to the reset, "" when unknown. */
  resetIn: string
  /** "dimanche vers 15 h" when the meter is likely to reach 100 %, else null. */
  hitText: string | null
  estimated: boolean
  stale: boolean
}

export type ModeRow = { label: string; hours: string; verdict: 'ok' | 'tight' | 'no' }

export type SessionRow = { title: string; mode: string; ptsPerH: number; agents: number }

export type View = {
  /** Unix seconds when this view was built. */
  at: number
  /** Unix seconds of the dashboard it comes from. */
  generatedAt: number
  hint: { glyphs: string; text: string; tone: Tone }
  meters: MeterRow[]
  advice: { tone: Tone; title: string; body: string; actions: string[] } | null
  modes: ModeRow[]
  modesAreTight: boolean
  /** A few words on the limit resets held ("2 resets en réserve, …"), "" when there is none. */
  resets: string
  sessions: SessionRow[]
  /** Week chart for surfaces that draw `Svg`. */
  svg: string | null
  /** Text chart for the terminal: the elapsed part, then the projected part. */
  spark: { done: string; ahead: string } | null
  problems: string[]
}

declare module 'claude-code' {
  interface PluginState {
    'cld-help': { view: View | null }
  }
}
