# GUI specification (`app/`, binary `cld-help`)

Read `docs/SPEC.md` first, then `crates/cld-engine/src/types.rs` and `docs/spec/contract.md`
(sections 6 and 7: the JSON you display), and `docs/research/06-toolchain-probes.md` (what works on
this machine, and the only reliable headless screenshot recipe: an isolated `kwin_wayland
--virtual`; never run it without the isolated XDG directories).

Qt 6.12 Quick, C++20, CMake + Ninja, `qt_add_qml_module`. KF6 StatusNotifierItem and KF6
Notifications are available without extra-cmake-modules. QtCharts is not installed; draw charts
yourself with Qt Quick Shapes (or Canvas where simpler). The app name shown to the user is
"Cadence".

## Goals

The most useful screen must be readable in three seconds: where the week will end, whether to
speed up or slow down, what can be afforded. Clean, calm, beautiful, native-feeling on KDE Plasma,
French. Statistics live on their own pages and never crowd the first one.

## Architecture

- C++ `Backend` (QML singleton): `dashboard` (QVariantMap), `fresh`/`stale`, `lastError`,
  `cldAvailable`. It watches `dashboard.json` in the state directory (directory watch plus a 30 s
  fallback timer, both stopped while the window is hidden) and exposes
  `call(method, args) -> requestId` + `result(requestId, data)` / `failed(requestId, message)`,
  implemented with asynchronous `QProcess` runs of `cld api …`. `cld` is looked up in: `CLD_BIN`,
  next to the app binary, `~/.local/bin/cld`, `PATH`.
- Fixture mode `--fixture DIR`: the dashboard is `DIR/dashboard.json` and `call("x", …)` answers
  from `DIR/x.json`. You own `fixtures/`: write `fixtures/gen.py` producing the scenarios
  `on_track`, `will_hit`, `under_use`, `burn_before_reset`, `first_run` (import running, no
  forecast yet) and `stale` (collector stopped), each with a realistic week (168 hourly points,
  fan, history of a dozen windows, modes, live sessions, plan simulation) and every API method of
  the contract. Field names must match `types.rs` and the contract exactly: the core has a test
  that deserialises these files.
- `--screenshot FILE --page ID [--size WxH] [--theme dark|light]`: render one page with animations
  disabled, save the PNG with `QQuickWindow::grabWindow`, exit.
- `--tray`: start hidden in the tray. Single instance: a second launch raises the first window.
- Tray (KStatusNotifierItem): icon = a ring drawn with QPainter showing the primary meter, colour
  by advice tone; tooltip "34 % → 91 % · reset dans 6 j 23 h"; left click toggles the window;
  menu Ouvrir / Rafraîchir / Quitter. Closing the window hides to tray (a setting).
- No network access. Settings are read and written through `cld api config-get` / `config-set`.

## Visual language

- Own theme (the Controls Basic style ignores the system palette): a `Theme` singleton with dark
  and light palettes following `Qt.styleHints.colorScheme`. Dark is the reference (the user's
  desktop is dark, accent blue `#315BEF`, font Inter with tabular figures).
- Semantic tones used consistently everywhere: `ok`, `warn`, `danger`, `opportunity` (room to use
  more), `info`. One colour per model family across all charts, plus a neutral one for
  "hors de cette machine" (non-local). Check contrast in both themes.
- Surfaces: large rounded cards with a hairline border, generous spacing, big numerals, small
  quiet labels. Depth through tone and borders, not blur: do not use `MultiEffect`,
  `ShaderEffect` or `layer.enabled` (memory, and they do not render headless).
- Motion: short eased transitions when values change; nothing animates continuously while idle.
- Numbers in French format: decimal comma, no-break space before `%`, "6 j 23 h", "jeu. 19 nov.
  à 21 h".
- Responsive: navigation rail with labels from 900 px, icons only below, bottom tab bar under
  620 px (the handheld screen is about 590 x 950 logical pixels). Cards reflow to one column.
  Minimum window 380 x 560, default 1180 x 760.
- Every data state is designed: loading skeleton, first run with import progress, stale collector
  (banner with a "Démarrer le collecteur" action), estimated meter (badge "estimé"), empty lists.

Use the `dataviz` skill and the `frontend-design:frontend-design` skill for guidance if they are
available to you; adapt their web advice to Qt Quick.

## Pages

1. **Aujourd'hui** (`overview`, default)
   - Header: week label, regime chip ("Semaine de cours"), reset countdown, freshness dot.
   - Hero gauge of the primary meter: 270-degree arc; used part in the tone colour; a marker at
     the forecast `p50` with its `p10`–`p90` band; a tick for the ideal pace; centre "34 %",
     under it "prévision 91 % (78–104)". A smaller gauge with the same grammar for each other
     meter (Fable).
   - Advice card: tone, title, body, up to three actions.
   - Three tiles: daily budget (spent / budget), pace (points ahead or behind, throttle factor),
     current burn (points per hour on 15 and 60 minutes, naive time to 100 %).
   - Week chart: observed line, ideal pace (dashed), typical week (thin), forecast fan from now
     (band `p10`–`p90`, dotted `p50`), 100 % line, "maintenant" marker, day gridlines, the moment
     of reaching 100 % when forecast; a crosshair tooltip on hover.
   - "En ce moment": live sessions with their rate in points per hour, mode chip, agent count, and
     a line for consumption made outside this machine.
   - "Ce que tu peux te permettre": the modes table (rate per meter, affordable hours, verdict
     chip, the recommended row highlighted) and the mix sentence.
2. **Semaine** (`week`): hourly bars stacked by family plus non-local, cumulative line, ranking by
   project and by session, split by model family.
3. **Historique** (`history`): one card per past window with its sparkline (`curve`), demand,
   peak, regime chip, badges (plafonnée, reset anticipé, estimée), non-local share, cost; a trend
   chart of weekly demand against the 100 % line; a detail view showing how the forecast evolved
   (`forecast-log`).
4. **Statistiques** (`stats`): range selector (7 j, 30 j, 90 j, tout); tiles (requests, output
   tokens, API-equivalent cost, session-hours, parallelism, cache hit ratio); weekday x hour
   heatmap; breakdowns by model, effort, project, entry point; token classes; top sessions.
5. **Abonnement** (`plan`): verdict card; one card per plan with the simulation (mean, blocked
   weeks, typical blocking moment, price difference); usage by regime; value of the usage against
   the price; unused euros per month; the exchange rate ("≈ 10 $ par point").
6. **Réglages** (`settings`): safety margin, day rollover, busy hours, plan and prices,
   notifications, "informer Claude du quota", calendar of holidays (add / remove spans), close to
   tray, and a "Données" section: the `doctor` checks with their fixes, the forecast accuracy
   table (`engine.accuracy`), database size, export.

Keyboard: Ctrl+1…6 switch pages, Ctrl+R refreshes, Esc hides. Tooltips explain every figure in
plain French (what "prévision", "rythme idéal", "points", "hors de cette machine" mean).

## Acceptance

- Builds with `cmake -S app -B <scratch>/build -G Ninja && cmake --build …` without warnings from
  your own code; `qmllint` clean on your QML where practical.
- Screenshots of every page for every scenario that matters, dark and light, at 1280 x 800 and at
  600 x 950, saved under `docs/screenshots/`. Look at them yourself and iterate until nothing is
  clipped, overlapping, misaligned or unreadable. Keep the number of image views reasonable
  (about 30).
- Measured and reported: start-up time to first frame, RSS after showing the overview (target
  under 150 MB), CPU while idle and visible (about 0 %), and while hidden.
- With `--fixture fixtures/first_run` and `--fixture fixtures/stale` the app explains what is
  happening instead of showing zeros.

## Additions after the first build (2026-11-13)

Built from the user's feedback on the first screenshots; the data side is described in
`docs/spec/engine.md` (sections 6.10, 7 and 8) and `docs/spec/contract.md` (section 7).

- **Overview, tab "Vue d'ensemble"**: a fourth tile "Autonomie" (days before 100 % at the usual
  rhythm and at the pace of the last 24 hours), the plain "maximum moyen par jour" in the budget
  tile, and the "Plan de la semaine" strip: one card per day with the points to spend, the usual
  consumption, the meter expected at the end of the day, a change marker ("8,2 → 7,3") when the
  budget moved, and two switches per day (bolt = "à fond", moon = "absent") that call
  `cld api day-set` and refresh the dashboard.
- **Overview, tab "Planifier"**: the modes table ("Heures permises", verdicts "Tient", "Juste",
  "Trop") and the simulator "Et si…" (model, effort, hours per day, parallel sessions; computed in
  `qml/components/sim.js` from the mode rates and the remaining days).
- **History**: organic demand and deliberate fill-up shown separately.
- **Week chart**: y-axis clamped between 110 and 140 %, forecast fan clipped with a fade.
- **Screenshots**: `tools/screenshot.sh` (isolated virtual compositor; fixture or real state
  directory; scroll, click, hover and tab options).
