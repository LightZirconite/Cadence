# Engine specification (`crates/cld-engine`)

Pure, deterministic library. Input and output types are in `crates/cld-engine/src/types.rs`
(authoritative; read it first). Public API:

```rust
pub fn compute(input: &EngineInput) -> EngineOutput;   // never panics; problems go to `warnings`
pub fn tune(input: &EngineInput) -> Option<Hyper>;     // grid search, None if history is too short
```

Rules: no I/O, no clock (`input.now` only), no global state, no `HashMap` iteration order in
results (use `BTreeMap` or sort), a seeded PRNG (`config.seed`; implement SplitMix64 or
xoshiro256++ in `rng.rs`, no `rand` dependency). The same input must give a byte-identical output.
Time zone conversions use the `jiff` crate (fall back to `chrono` + `chrono-tz` only if `jiff`
fails to build). Every division is guarded; every `f64` in the output is finite.

Vocabulary: `U` = current meter value (percentage points), `W` = nominal window length. Indices
`j` are hours counted from a window start.

## 0. Facts about the real data (read before designing)

Measured on the user's machine on 2026-11-12 (details in `docs/research/02`, `03`, `07`):

- The account (plan "Ultra", legacy tier id `max_20x`) has no 5-hour window. Two meters exist: a
  weekly all-models meter and a weekly Fable-scoped meter whose allowance is 50 % of the weekly
  one. The weekly reset is a fixed slot, Thursday 20:00 UTC, but off-cycle resets happen (one on a
  Sunday, others after gaps), and the slot itself moved in October.
- Meter history is short and uneven: about 30 days of integer percentages every 15 minutes with
  gaps of hours (the source only records while the desktop app runs), plus a sparse legacy series
  going back months. New samples will be denser and carry one decimal.
- **Most consumption can be invisible locally.** In two recent weeks the meter reached 91 % and
  95 % with almost no local token usage (cloud sessions, web, other machines). The forecaster must
  therefore be driven by the meter series itself; local token usage only refines it.
- Weeks often end with a deliberate last-minute burn (the user empties what is left before the
  reset), and some weeks are capped at 100.
- Rough calibration from two clean bursts: about 10 USD of API-equivalent cost per point of the
  weekly meter (`default_pts_per_usd` is about 0.1).

The engine must degrade gracefully with 3 or 4 usable weeks and get better as data accumulates.
The algorithms below are the design. If the real-data backtest (section 10) shows that a variant
is measurably better, the variant may replace the default as long as the output contract is kept
and the reason is written at the top of the module.

## 1. Resets, segments and the demand series (`windows.rs`)

Per meter, from the samples sorted by time:

1. Clean: duplicates at the same timestamp keep the highest-priority source (`mod` > `api` >
   `statusline` > `cli_cache` > `desktop_history` > `import:*` > `mod_idle`), then the last one.
   A `mod_idle` reading (re-sent from the cache of an idle session) is kept only when it agrees
   within one point with the level the fresh readings show: it never moves the meter.
2. Resets: a reset lies between two consecutive samples when their `resets_at` differ by more than
   30 min, or when `pct[i] <= pct[i-1] - max(2.0, 0.3 * pct[i-1])`, or when the fall is a confirmed
   limit reset (below). The reset time is the earlier `resets_at` when it falls between the two
   samples (moved to the last grid slot before the later sample when several slots lie between
   them: a meter unread for weeks), else the grid slot between them, else the timestamp of the
   later sample. Every known `resets_at` in the past is also a reset.
3. Segments: the intervals between consecutive resets. Inside a segment the meter restarts from
   the segment's `base` (0 after a full reset) and must be non-decreasing: apply a running maximum
   (decreases under 1.5 points are noise). Points of the segment are counted above `base`.

Limit resets (1.1). Claude grants resets that the user spends by hand ("Reset for free"): the
weekly slot does not move, the meter falls at once. A weekly reset puts the meter back to zero; a
scoped one (Fable) gives back only the share spent on those models, so the all-models meter falls
to what the other models used. A fall off the slot of at least `max(3, 0.08 * pct)` points is such
a reset when a later fresh reading, at least 4 minutes after it, confirms the lower level and the
meter does not jump straight back to the old one within 12 hours (a late reading does; so the
last reading of the series waits for the next one, unless it comes from `desktop_history`, which
asks the account and not a cache, and shows the meter emptied: from 20 or more to 5 or less).
A meter emptied that way, or fallen by more than a scoped reset can give back (`100 * share`, plus
3 points) to 20 or less, is a full reset: `base` 0, and what the later sample shows is new usage
unless a scoped meter proves a scoped reset. Otherwise, what remains on the meter was consumed
before the reset and is the `base` of the new segment: the later sample's value when the two
readings are less than 45 minutes apart or the fall is small; across a longer gap, `pct_before -
share * scoped_before` when a scoped meter of this one fell to under 30 % of its value at the same
time and that remainder is at most the later sample (a scoped reset), else 0 (a full reset
followed by new usage). `MeterOutput.resets` lists the limit resets of the current window
(`limit_reset` when `to_pct <= 1`, else `scoped_reset`; `plan_change` instead of `limit_reset`
within 24 h of an `EngineInput.plan_changes` entry: a new subscription restarts the meter too); `WindowSummary.given_back_pts` sums
`from - to` of the resets inside a window.
4. Demand series: `pts[h]` = points consumed in clock hour `h`, computed per segment as in
   section 4. It is defined across resets: a reset does not erase demand.

Grid windows are slices of the demand series aligned on the current anchor `A` (the current
`resets_at`): `G_k = [A - (k+1)W, A - kW)`. They are the unit of history, even when a past reset
did not coincide with the grid. Per grid window: `demand = sum(pts)` (may exceed 100 after an
off-cycle reset), `peak_pct` = highest sample, `extra_resets` = resets strictly inside (more than
30 min from both ends), `capped_hours` = hours spent at 99.5 or more, `capped = capped_hours >= 1`
(reaching 100 in the last hour before the reset is a fill-up, not a cap).

Stale anchor (`now >= A`): advance `A` by `W` until `now < A` and warn; the current window then has
no sample (`used = 0`, `stale = true`). No anchor at all: use drop-detected resets; with at least
two drops about a multiple of `W` apart (within 1 h), take the median of `drop_ts mod W` as phase;
otherwise the only window is the current segment and the forecast method is `linear`.

The *primary meter* is the first meter with `window_s >= 6 days` and no `parent`. Meters whose
window is shorter than one day skip sections 5 to 10: `linear` forecast (6.6), same pace target,
no window history.

## 2. Hourly local cost

`hours` is given in clock hours; keep the cost per family for each hour. From `mode_hours` keep,
per hour, the session-hours `SH[h]` (`session_minutes / 60`) and the cost per (mode, family).
Prorate by overlap when a window boundary is not hour-aligned. `HourUsage.human_minutes` (minutes
of the hour led by the user, see the contract, section 3.1) is carried in the input for future
tuning; the engine does not read it yet.

## 3. Exchange rate: tokens to points (`rates.rs`)

Hypothesis: a meter moves in proportion to API-equivalent cost, with a multiplier `beta_f`
(points per USD) that may differ per family. Non-local usage only ever adds points, so the fit
must be robust to one-sided contamination.

Observed curve per segment: `u(t)` = linear interpolation between consecutive samples when their
gap is at most 45 min, with `u(segment_start) = 0` when the first sample is within 45 min of the
start. Larger gaps are *gaps*.

Blocks: walk the hours covered by non-gap parts; accumulate consecutive hours into a block until
its `du >= 3.0` points or it spans 24 h. Drop blocks during which `u >= 99.5`.

Stage A (pooled): among blocks with `cost >= c_min` (`c_min = max(0.5 USD, 5 % of the median block
cost)`) and `du >= 1`, compute `q = du / cost`. Keep `K = { P05(q) <= q <= P60(q) }` (the upper
part is the one contaminated by non-local usage). `beta0 = sum(du) / sum(cost)` over `K`, then
refine twice: `K' = { du_b - beta0 * cost_b <= 1.5 + 0.2 * beta0 * cost_b }`, recompute `beta0`
over `K'`. Weight blocks by cost: the few high-volume local bursts are the cleanest evidence.
Stage A is valid with at least 4 blocks in `K'` and `sum(du) >= 12`.

Stage B (per family): for families holding at least 10 % of the cost in `K'` and having at least
6 blocks where they hold at least 60 % of the block cost, solve

```
min  sum_b (du_b - sum_f beta_f c_fb)^2 + sum_f lambda_f (beta_f - beta0)^2 ,  beta_f >= 0
lambda_f = 0.3 * sum_b c_fb^2
```

by projected coordinate descent (200 sweeps). Other families keep `beta0`. Accept stage B only if
the leave-one-day-out absolute error drops by at least 5 % versus stage A.

Fallbacks, in order: a meter with a `parent` and `allowance_share = s` uses
`beta_f(parent) / s` until it has its own fit; `config.default_pts_per_usd`; stage `none` (no
local estimate, no mode rates; say so in `warnings`).

`RateFit`: `mape` over `K'`; `non_local_share` = points not explained by local cost over observed
points, on the fitted period. For the primary meter `usd_per_point = 1 / beta0` and
`weekly_allowance_usd = 100 / beta0`.

## 4. Hourly points (`curve.rs`)

`local[h] = sum_f beta_f * cost_f[h]`.

- Hours inside non-gap parts: `pts[h] = max(0, u(end) - u(start))`.
- A gap has a known total `du`. Explained part `e = min(du, sum(local))` goes to the gap's hours in
  proportion to `local[h]`. The unexplained part `du - e` goes in proportion to the hour-of-week
  profile of well-observed hours (mean `pts` per local weekday and hour over non-gap hours of the
  last 8 weeks; uniform when that profile is empty). Gaps longer than 3 days are left empty and
  their hours marked unobserved.
- A segment with no usable sample: `pts[h] = local[h]`, flagged estimated.
- Non-local points are computed per block, not per hour (quantisation):
  `nl_block = max(0, du - sum(local) - 1.0)`, spread like the unexplained part above.

Per grid window: `observed_frac` = share of its elapsed hours in non-gap parts; `estimated` =
`observed_frac < 0.25`; `final_pct` = `demand`; `daily_pts` (7 values), `curve` (cumulative every
6 h, 29 values), family split with a `non_local` entry, `session_hours`, `cost_usd`.

4.1 Organic demand. Weeks often end with a deliberate burn of what is left ("fill-up"). One
function (`curve::organic_pts`) detects it for a complete window: in its last 6 hours, the part
of each hour's points above `max(2.0, 3 x median of the window's active-hour points)` (active =
more than 0.05 point) is fill-up. `fillup_pts` = the total; *organic points* = hourly points
minus that excess, *organic demand* = their sum (`final_pct - fillup_pts`). The current window
has no fill-up. Everywhere a past window is used as evidence of what the user needs, the engine
uses organic points: analog candidates (`C_w`, `R_w`, cumulative curves, typical curve, the
similarity scale), the pace profile, the regime cluster means, the backtest's actual value and
the plan advisor. Reaching 100 in the last hour is a fill-up, not a cap (`capped` ignores the
last hour).

Current window: `used_pct` = last sample; `used_pct_est` = last sample + `beta * cost` since that
sample (prorate the current clock hour by time), never above 100 unless a sample says so.
`stale` = the last sample is older than 20 min while local cost exists after it, or older than
6 h. `demand_so_far` = `sum(pts)` over `[A - W, now)` (equals `U` when no off-cycle reset happened
this week). Everything below uses `U = used_pct_est` and `D = demand_so_far`.

## 5. Regimes (`regime.rs`)

The user has two kinds of weeks: *busy* (school: little weekday daytime usage) and *free*
(holidays). Feature per complete grid window: `day_share` = share of its points consumed Monday to
Friday between `busy_hours_from` and `busy_hours_to`, local time.

- Fewer than 6 complete windows with `observed_frac >= 0.5`, or 1-D 2-means on `day_share`
  (initialised at min and max) gives centroids less than 0.12 apart: single regime `normal`.
- Otherwise the low-`day_share` cluster is `busy`, the other `free`.
- A window with less than 1 point of demand is `away`.
- `calendar` spans of regime `busy`, `free` or `away` override the label of any window they
  cover by more than half. `intense` is no week-level regime: it never labels a window.

Current window: prior `p_busy` = Laplace-smoothed share of busy windows among the last 8. Update
with the weekday daytime hours already elapsed: Gaussian likelihood of the points observed in
those hours under each cluster's mean and standard deviation for the same hours (standard
deviation floored at 1.0 point). No such hour elapsed: posterior = prior (`basis = "prior"`).
A `busy` or `free` calendar span covering `now` forces 0.97 or 0.03 (`basis = "calendar"`). An
`away` span covering `now` makes the current window an away week only when it covers more than
half of that window; shorter `away` spans and every `intense` span are day modes (6.10): they
weigh the hours they cover and leave the regime alone. French labels:
busy = "Semaine de cours", free = "Vacances", normal = "Semaine normale", away = "Absence".

## 6. Forecast: weighted analog ensemble (`forecast.rs`)

Let `x = now - (A - W)`, `j0 = floor(x / 3600)`, `frac` the elapsed fraction of hour `j0`.
Candidates = complete grid windows of the same meter with `observed_frac >= 0.25` (at most
`history_windows`). For each candidate `w`:

```
C_w = sum_{j<j0} pts_w[j] + frac * pts_w[j0]          demand by the same point of the week
R_w = demand_w - C_w                                  what that week still consumed afterwards
```

6.1 Weights `omega_w ∝ recency * regime * similarity * quality`:

- recency = `exp(-age / recency_tau)`, `age` in windows;
- regime = `p_busy` if `w` is busy, `1 - p_busy` if free, 1 if normal; away windows get 0.2 times
  that (and 5 when the calendar says the current window is `away`, the others then get 0.05);
- similarity = `exp(-d^2 / (2 sim_sigma^2))`, `d = sqrt(mean over fully elapsed days of
  ((D_now[d] - D_w[d]) / s)^2)`, `s = max(2.0, median(organic demand_w) / 7)`; no full day
  elapsed: 1. Days of the current window that the user declared away or intense for more than
  half of their hours (6.10) are left out of the mean: the declaration explains their level;
- quality = `0.4 + 0.6 * min(1, observed_frac / 0.6)`, halved when the window has an off-cycle
  reset inside (`extra_resets > 0`: a reset in the middle of a week changes how the rest of it
  is used).

Normalise (uniform if the sum is zero). `n_eff = 1 / sum(omega^2)`.

`C_w` and `R_w` are taken on the organic curve; `R_w = organic demand_w - C_w`. When the last
sample is older than `now`, the points of each analog that its local cost does not explain
between that sample and the same point of its week move from `C_w` to `R_w` (`U` only adds local
cost after the last sample).

6.2b Budget term. A share `a` of the user follows the meter rather than the work (`a` = 0.8 x the
share of complete weeks whose peak reached 85 %, 0.3 with fewer than 3 weeks). Each analog's
remaining demand is the sum of a work part `Rd_w = (1 - a) * d` and a budget part
`Rb_w = a * room * phi`: `d` is its remaining organic demand weighted by the day modes (6.10),
`room = 100 - U` the headroom left now, and

```
phi    = min(1, (b + g) / (max(5, room_w) + g))       share of the headroom that gets used
room_w = 100 + given_back(x) - C_w                    headroom the analog had at the same point
g      = 6 * min(1, weighted hours left / 24)         pull of the 100 % line, in points
```

- `given_back(x)` only counts the limit resets the analog had used by that point of its week: one
  that came later was not part of its headroom yet.
- `g`: whatever the analog did, a user who steers by the meter uses part of what is left. The pull
  fades over the last day, when there is no time left to catch up, and when the days left are
  declared away. Along the hourly curves it follows the analog's own hours, so it is 0 now.
- `b` is the same remaining demand under softened day weights: an away hour only loses `l` of its
  distance to a normal hour, because a budget-driven user makes up on the other days for most of
  what an away day removes. `l` is learned from the candidates: how far below the other weeks (or
  below 100 with fewer than 2 of them) the weeks with at least one day away landed on the meter,
  divided by their mean share of away hours, in [0, 1], averaged with the prior 0.5 counted as one
  week.

The two parts stay apart because the multiplier of 6.2 only belongs to the first: a heavy start
says that the work is heavy, not that a user aiming at 100 % will go past it. With one multiplier
over both, a week that restarted from 0 on a limit reset was forecast at 109 %. Against the final
meter of the six evaluable real weeks (39 checkpoints), the mean error went from 11.8 to 9.6
points.

6.2 Intensity elasticity. Does a week that started hotter than usual stay hot, or does the user
slow down after a burst? The data decides: the multiplier is a signed elasticity `eta` of the
rest of the week to the intensity so far.

```
h_cap  = max(2.0, P90 of the positive hourly organic points of the candidate windows)
D'     = sum over the elapsed hours of this window of min(pts[j], h_cap)   (at most D)
C'_w   = organic curve of w winsorised at h_cap, at x (minus the same unexplained part as C_w)
lambda = C_typ / (C_typ + kappa) * min(1, elapsed seconds / 86400)    C_typ = weighted median of C_w
mult_w = exp(eta * lambda * ln(clip((D' + 1) / (C'_w + 1), 0.25, 4)))
```

`eta > 0`: hot weeks stay hot (`eta = 1` is `ratio^lambda`); `eta < 0`: the user compensates;
`eta = 0` (the default of `Hyper`, neutral until `tune()` finds evidence): `mult_w = 1` and
`kappa` plays no part. Nothing is inferred before a full day has elapsed, the hours are
winsorised so that a single burst (a fleet of agents) does not set the ratio, and the hours the
user declared (6.10) are left out of both `D'` and `C'_w`. `eta` is kept inside [-2, 2].

6.3 Monte Carlo (`mc_draws`): draw `w` with probability `omega_w`, draw
`g ~ LogNormal(mu = -s^2/2, s)` with `s = noise_scale * 0.35 * sqrt(1 - elapsed_frac)`
(+0.25 when `n_eff < 3`), then

```
F = U + g * (mult_w * Rd_w + Rb_w)                     projected meter demand at the reset
```

`Rd_w` and `Rb_w` are the two parts of 6.2b. `p10`, `p50`, `p90` = quantiles of `F`; `p_hit` =
share of draws with `F >= 100`;
`waste_pts_p50 = max(0, 100 - p50)`. The output keeps the raw quantiles; generated French
sentences write any percentage above 200 as "plus de 200 %".

6.4 Hit time and risk of being blocked. For a draw, the first hour `j >= j0` where
`U + g * (mult_w * Rd_w(j) + Rb_w(j)) >= 100`, interpolated linearly inside the hour (the two parts
of 6.2b taken up to hour `j`). `hit_ts_p50` and `hit_ts_p10` are quantiles over the hitting draws,
reported when `p_hit >= 0.5` and `p_hit >= 0.15`.

Reaching 100 % is not a harm in itself: right before the reset it is a week used in full. `late` =
2 hours for a weekly window, 1/84 of the length of a shorter one. `p_block` = share of the draws
at 100 or more `late` before the end (never above `p_hit`; log-normal fit for the methods without
draws). `outcome` is the one verdict that the advice, the notifications, the reports, the app and
the mod go by:

| outcome | condition (first that holds) |
|---|---|
| `blocked` | `U >= 99.5`, more than `late` before the end |
| `full` | `U >= 99.5` |
| `unknown` | method `none` |
| `will_block` | `p_block >= 0.5` |
| `may_block` | `p_block >= 0.2`, more than 1/7 of the window left (on the last day a point kept is a point lost) |
| `full` | `p_hit >= 0.5` |
| `room` | otherwise |

6.5 Fan and typical curve. With 1000 draws, compute per future hour boundary the quantiles of
`U + g * (mult_w * Rd_w(j) + Rb_w(j))`: `series.fan`. Enforce `p10 <= p50 <= p90` and monotonicity in
time. `series.typical` = weighted median over candidates of `cum_w(j)` for the whole window.

6.6 Fallbacks. Fewer than 2 candidates: `linear`. With `d` = elapsed days (at least 0.25),
`p50 = U + (D / d) * remaining_days`; `p10` and `p90` divide and multiply the remaining part by
`1 + 0.6 * sqrt(1 - elapsed_frac)`. Elapsed and remaining days are counted in weighted hours
(6.10), and the fan and the hit times advance with them. With exactly one candidate, average
`linear` and that candidate's `U + R_w` for `p50`. Nothing usable (no history and less than 6 h elapsed): method
`none`, all quantiles = `U`, `p_hit = 0`.

6.7 Confidence: `high` when `n_eff >= 6` and the backtest error at this offset is at most 6
points; `low` when the method is not `analog`, or `n_eff < 3`, or that error is above 15, or the
meter is stale; else `medium`. When more than a third of the weight sits on capped windows (their
demand is a lower bound), add a warning and never report `high`.

6.8 Burn: `pts_per_h_15m` and `pts_per_h_60m` from the observed curve (the estimate when samples
are missing), `pts_today` since the last local rollover (`day_start_hour`), `pts_last_24h`,
`naive_hit_ts` at the 60-minute rate.

6.9 Method `parent`. When a meter has a `parent` with the same window, fewer than 2 analog
candidates of its own, and the parent's method is `analog` or `linear`, it is projected from the
parent's forecast. With `U_s` its value, `U_p` the parent's, `s = allowance_share` and

```
rho = w * share_now + (1 - w) * share_4     w = D_p / (D_p + 20), D_p = parent demand so far
```

where `share_now` and `share_4` are the shares of the scoped families in the parent's local
points of the current window and of the last four complete windows (one of them alone when the
other has no local point; `s` itself when neither has), each parent quantile and each fan point
maps to `F_s = U_s + max(0, F_p - U_p) * rho / s`. `p_hit` = share of the parent's draws whose
projection reaches 100 (log-normal fit through the projected quantiles when the parent is
`linear`); `hit_ts_p50` and `hit_ts_p10` = first crossing of 100 by the projected fan's p50 and
p90; pace and typical curve use the parent's analogs (typical curve scaled by `rho / s`);
confidence `low`; `n_analogs = 0`; `estimated` stays true while the meter has no sample of its
own in the window.

6.10 Day modes: the user's intent per day. A calendar span of regime `away` ("absent") or
`intense` ("à fond") of any length weighs every hour it covers. For hour `j` of a window, with
`a` and `i` the fractions of the hour covered by away and by intense spans (where both apply,
away wins: `i <= 1 - a`):

```
w[j]    = a * away_factor + i * intense_factor + (1 - a - i)      1 when nothing is declared
lift[j] = i > 0.5 and the hour starts between 08:00 and 24:00 local time
e_w[j]  = w[j] * (lift[j] ? max(pts_w[j], organic demand_w / n_h) : pts_w[j])
```

`away_factor` (default 0.05, kept inside [0, 1]) and `intense_factor` (default 2.0, inside
[1, 10]) come from the configuration. The lift makes an intense day count for at least a mean
hour between 08:00 and midnight even when the user is usually idle that day. The forecast uses
`e_w` in place of the organic points of every analog from `now` on:
`R_w = unexplained part + sum_{j >= x} e_w[j]`, and the cumulative curves behind the hit times
and the fan are built from the same values, so marking days as away lowers the projection and
marking them as intense raises it. Hours already elapsed are not rewritten; a declared hour is
only left out of the similarity (6.1) and of the intensity ratio (6.2). The pace profile gets the
same weights (7.1). Past windows are weighed by the spans that covered them when the backtest
replays them, and their use as analogs of another week is corrected for the modes they had
(`Win::set_normal_equivalent`, computed once in `prepare` for every complete window that a day
mode touches): with `a` and `i` the away and intense fractions declared over its hour `j`, an
hour with `a >= 0.5` is missing, an intense hour becomes `pts_o[j] / (1 + i (intense_factor - 1))`
(a partly away hour under one half is read as normal), and the missing hours are refilled with
`k * S[j]`, `k = sum(pts over the hours left) / sum(S over the hours left)` (their mean when `S`
is zero there). `S` is a blended habitual shape per local hour of the week:
`wb * P'[how] + (1 - wb) * L[how]`, `P'` = mean organic points of the undeclared hours of the
meter's complete windows (normalised), `L` the long-history shape (7.1), `wb = n_obs / (n_obs +
6)` over those windows. A window with no hour left keeps its points (an away week is handled by
its regime). These normal-rhythm points (`pts_a`, `cum_a`, `organic_a`, `daily_a`) replace the
organic points of the analog everywhere the forecast reads a candidate (`C_w`, `R_w`, the curves,
`h_cap`, the similarity, the unexplained part), in the pace profile `P` and in the typical
curve; the current window's weights then apply on top as above. The backtest's actual value, the
regime features and the plan advisor keep the points as consumed. The core passes every stored
day mode, past ones included (`pipeline::calendar_spans`), so nothing is needed there.
`DayPlan.mode` = `away` when away spans cover more than half of the day, else `intense` when
intense spans do, else `normal`.

## 7. Pace and daily budget (`pace.rs`, day plan in `engine.rs`)

Target `T = 100 - safety_margin_pts`. The ideal pace is not a straight line: it follows when the
user is usually active.

7.1 Activity profile. Analog profile `P[j] = sum_w omega_w * organic pts_w[j]` (the fill-up is
already removed, section 4.1; analogs at their normal rhythm, 6.10). Long-history shape `L`:
share of local cost per local weekday and hour (168 buckets) over the `history_windows` weeks
before the current window of the primary meter (the week being forecast does not define its own
rhythm), each hour weighted by `exp(-age_weeks / recency_tau)`, mapped onto the window's hours.
`L` says *when* the user works, not how much one burst cost: each hour's cost is winsorised at
the 90th percentile of the positive hourly costs of that period, and the clock hours of a
detected fill-up of the primary meter's past windows (an hour of the last 6 whose points exceed
the fill-up threshold of 4.1) are left out (`curve::long_shape`, `curve::mark_fillup`). The
fill-ups are known only once the hourly points exist, so `prepare` builds `L` twice: a first,
winsorised pass without that exclusion is the fallback shape of the gap redistribution (section
4), the second one is the `L` used everywhere else. Both normalised over the window:

```
a[j] = w * P[j] + (1 - w) * L[j]        w = n_obs / (n_obs + 6), n_obs = sum of the candidates' observed_frac
```

No local history: `a = P`; nothing at all: uniform. The first-pass `L` (above) is the fallback
shape of the gap redistribution (section 4) when no hour is well observed. Its cumulative share
before any day mode is `A0n(j)` (the neutral rhythm, used for the past days of 7.2). Day modes
(6.10) then reshape it:
a lifted hour is raised to the mean hourly share of the profile, every hour is multiplied by
`w[j]`, and the result is renormalised (should everything be weighted to nothing, the habitual
profile is kept). An intense day so takes a larger share of what is left and the other days give
way; an away day gets next to nothing. Cumulative share `A0(j)` over the whole window.

- `series.ideal`: `T * A0(j)`, hourly, whole window.
- `ideal_now_pct = T * A0(x)`, `delta_pts = U - ideal_now_pct`, `status`: `ahead` when
  `delta > max(3, 0.05 T)`, `behind` when `delta < -max(3, 0.05 T)`, else `on_track`.
- `today_budget_pts = max(0, T - U) * (A0(day_end) - A0(x)) / (1 - A0(x))`, `day_end` = next local
  rollover, capped at the window end (all that is left when `1 - A0(x)` is about zero).
- `today_planned_pts`: the same budget as it stood at the start of today. With `t0` = the last
  day rollover (or the last reset when it is later) and `U0 = U - today_spent_pts` the meter
  then: `max(0, T - U0) * (A0(day_end) - A0(t0)) / (1 - A0(t0))`. The profile is today's (a day
  mode changed during the day replans it).
- `throttle = (T - U) / (p50 - U)` when `p50 - U >= 0.5`, clipped to [0, 10].
- `expected_session_h_remaining` and `needed_pts_per_session_h`: set by section 8 (`H_eq`).
- `days_remaining = (window_end - now) / 86400`; `max_pts_per_day = max(0, T - U) /
  max(days_remaining, 1/24)` ("points par jour à ne pas dépasser"). With day modes the divisor
  is the weighted time left, `sum_{j >= x} w[j] / 24`: the figure is that of a normal day (three
  days away out of seven left raise it, an intense weekend lowers it).
- `runway_days_usual` = days from now to `hit_ts_p50` (None when it is not reported);
  `runway_days_recent = (100 - U) / pts_last_24h`, counted inside the current window only: None
  during the first 24 hours after a reset (a burst right after it, or the fill-up of the week
  before, says nothing about the days to come), when that rate is zero, or when the result is
  after the reset. `burn.pts_last_24h` keeps the plain last 24 hours.

7.2 Day-by-day plan (`MeterOutput.days`, meters of at least a day). Local days roll over at
`day_start_hour`, clipped to the window; one entry per day from the window start to the reset,
`when` = `past` | `today` | `future`, label "ven. 13" (date of the day's rollover).

- `mode`: `normal`, `intense` or `away` (6.10).
- `actual_pts`: points consumed that day (past days and today so far).
- `budget_pts`, the current, adapted value: past = what could be spent that morning, like today's
  budget but at the neutral rhythm: `max(0, T - U_d) * (A0n(end) - A0n(start)) / (1 - A0n(start))`
  with `U_d` the meter at the start of the day (no day-mode weight, so that marking a day as "à
  fond" or "absent" never moves a past day's budget or status). On a day a limit reset was used
  (`reset_used`): `100 - U_d` before it (the reset gave it back), plus the part of the new
  allowance from the reset to the end of the day, by the same formula. The first version kept the
  initial plan of the week for every past day: three days after a reset it still judged them
  against the few points the old allowance had left;
  today = `today_spent_pts + today_budget_pts`; future = `max(0, T - U) * (A0(end) - A0(start)) /
  (1 - A0(now))`, so that today's remaining budget and the future budgets add up to `T - U`.
- `planned_pts`, the budget as it stood at the start of today: past = `budget_pts`; today =
  `today_planned_pts`; future = `max(0, T - U0) * (A0(end) - A0(start)) / (1 - A0(t0))`. Today's
  and the following days' planned budgets add up to `T - U0`. Spending more than planned today
  lowers the following `budget_pts` under their `planned_pts`; spending less raises them as the
  unused hours of today go by. The budget is a guide: it can be exceeded, the next days pay.
- `expected_pts`: increase of the fan p50 over the day (today from now; 0 for past days).
- `end_pct_budget`: past = the meter at the start of the day (or after its reset) plus the budget;
  today = `U + today_budget_pts`, then cumulated with
  the future budgets (reaches `T` on the last day). `end_pct_expected`: fan p50 at the end of the
  day (past days: the meter at the end of the day, which restarts at a reset used).
- `status`: past days against that budget, `over` when `actual > 1.15 * budget + 1`, `under` when
  `actual < 0.6 * budget - 1` (never on a day declared away), else `ok`; always `ok` for a day that
  ended before the last limit reset used, which wiped it. Today against what was planned at its
  start: `over` when `today_spent_pts > 1.15 * planned_pts + 1`, else `ok` (never `under` before
  the day is over). Empty for future days.

### 7.3 A limit reset planned on a day (`pace.rs`, `grants.rs`)

The user may plan a held limit reset on a day of the window (`ResetGrant.planned_at`, the start
of that local day), like a day mode. The earliest weekly reset planned on a day that is not over,
and not expired by then, reshapes the plan of every weekly meter. With `r` its hour (now, when
the planned day is today) and `share(a, b, e)` the share of the rhythm `A0` of `[a, e)` that falls
in `[a, b)`:

- what can be spent between `from` (meter at `u`) and `to`:
  `(100 - u) * share(from, min(to, r), r)` before the reset (everything up to 100: the reset
  gives it back, and what is not spent by then is lost), plus `T * share(r, to, end)` after it;
  without a planned reset, `(T - u) * share(from, to, end)` as in 7.1. `today_budget_pts`,
  `today_planned_pts`, `max_pts_per_day`, `throttle` and the days' `budget_pts` / `planned_pts`
  all come from this one function, so today's remaining budget and the future budgets add up to
  `(100 - U) + T`;
- `end_pct_budget` follows the meter: 100 on the eve, from zero again on the planned day
  (`DayPlan.planned_reset`), `T` at the end;
- the ideal pace (`ideal_now_pct`, `series.ideal`) climbs to 100 at `r`, then from zero to `T`.
  It also restarts from zero at the last limit reset used inside the window (`last_reset_ts`):
  after a reset the meter is compared with the pace of what is left, not of the whole week.

What the reset is worth on a day is counted in capacity, not in habit: at the usual rhythm a week
fits in one allowance with or without a reset. `C` = what the user can consume in a week when
pushing = the record day of the history divided by the largest share of the weekly rhythm a day
carries, at least the largest week observed, at most 300. Used at hour `r`, the meter can be at
`then = min(100, U + C * (A0(r) - A0(x)))` and `after = min(100, C * (1 - A0(r)))` points of the
fresh allowance can still be consumed: the reset adds `gain = clamp(then + after - 100, 0, 100)`.
Too early it throws away what was not consumed yet, too late it gives back points there is no
time to use. `DayPlan.reset_gain_pts` gives it for the start of each day left (today: the better
of now and tonight, the reset waiting for the meter to reach 100). For the planned grant,
`GrantOutput.plan` carries `gain_pts`, `meter_then_pct`, `usable_after_pts`, `lost_pts`
(`100 - gain`) and, when another day of the window brings at least 10 points more, `best_at` /
`best_gain_pts` with the verdict `poor` (`good` otherwise, `expired` when the reset expires
before the planned day, which then does not reshape the plan). Its `action` is `planned`, its
`summary` reads "prévu samedi : jusqu'à +60 pts[, dimanche serait mieux]", and the headline
advice carries that line first. A scoped reset planned on a day gets the prognosis only: what it
gives back that day (`share x` the scoped meter's projection) capped by `after`; the budgets do
not move.

## 8. Modes: what the user can afford (`modes.rs`)

Evidence period: the last 6 complete grid windows plus the current one. For mode `m` and meter `M`:

```
rate_M[m] = sum_h sum_{f in families(M)} beta_Mf * cost_f(m, h)  /  sum_h session_hours(m, h)
```

A rate needs at least 3 session-hours of evidence; otherwise it is extrapolated from the
best-documented mode of the same family through `config.effort_multipliers` (`estimated = true`).
Rows: every mode with at least 0.5 session-hour of evidence, plus, for each family seen, the
efforts medium, high, xhigh and max. Effort `unknown` is displayed as the family name alone.
Labels: "Fable · effort max", "Opus · effort moyen", "Sonnet · effort élevé" (low = faible,
medium = moyen, high = élevé, xhigh = très élevé, max = max).

Budget of a meter `B_M = max(0, T_M - U_M)`: what is left on it. Consumption made outside this
machine is not deducted (it is unknown in advance and already in `U_M` when it happened). Usual
rate `r_bar` = average of the known (not extrapolated) mode rates on the primary meter weighted
by `share_recent` (plain mean when every share is zero). Expected remaining work in equivalent
session-hours `H_eq = max(0, p50 - U) / r_bar` on the primary meter (0 when `r_bar` is 0). It sets
`pace.expected_session_h_remaining = H_eq` and `pace.needed_pts_per_session_h = B_M /
max(0.5, H_eq)` on every meter of at least a day (None when no mode has a rate).

- `hours_affordable = min over affected meters of B_M / rate_M[m]`;
- `projected_final_M = U_M + rate_M[m] * H_eq`;
- verdict `ok` when every affected meter stays at or under its target, `tight` when under 102,
  else `no`; `exhausts_ts` (when `hours_affordable < H_eq`) = the moment the remaining activity
  profile (pace profile from now, `(A0(t) - A0(x)) / (1 - A0(x))`) reaches the fraction
  `hours_affordable / H_eq`.

`ModesOutput.note` says in one French sentence that hours are session-hours with what is left on
the meters and that consumption made outside this machine is not deducted.

Order rows by capability: family fable > opus > sonnet > haiku > other, then effort max > xhigh >
high > medium > low > unknown. `recommended` = first row with verdict `ok`. `current` = mode with
the most session-hours in the last 24 h. `share_recent` over the last four windows.

Mix: primary `p` = most capable mode with a known rate, fallback `f` = most used mode with a lower
rate on the primary meter. Maximise `h_p` in `[0, H_eq]` subject to, for each meter,
`U_M + rate_M[p] h_p + rate_M[f] (H_eq - h_p) <= T_M`. Text: "≈ 6 h de Fable · effort max,
puis Opus · effort moyen". `parallelism = sum(session_minutes) / sum_h max_f(active_minutes)`.

## 9. Plan advisor (`plan.rs`)

Uses the demand of the last 12 complete grid windows of the primary meter with
`observed_frac >= 0.5`; with fewer than 4, add the others and set `confidence = "low"`. Fewer than
3 windows in total: `insufficient_data`.

Every statistic uses organic demand (section 4.1): `mean`, `median`, `max_final_pct`,
`by_regime`, `mean_unused_pct` (unused share of a window = `max(0, 100 - organic)`), blocked
windows and fits. For each plan `p`: `ratio = p.capacity / current.capacity`; simulated value of
a window = `organic_w / ratio` (a capped window counts as a lower bound); `blocked` when it reaches 100;
`typical_block` = median over blocked windows of the first hour where `cum_w(j) / ratio >= 100`,
in local time ("dimanche vers 15 h"); `fits` = blocked share at most 10 % and `p90 <= 95`.

Verdict:

1. `capped_windows / windows >= 0.3`: `upgrade` to the cheapest selectable larger plan if any,
   else `extra_usage`.
2. Else a cheaper selectable plan that `fits`: `downgrade` to the cheapest one that fits.
3. Else `keep`.

The body always states the under-use (`mean_unused_pct`, `unused_eur_per_month = price * mean
unused / 100`), the split by regime (`by_regime`: "en semaine de cours 74 %, en vacances 100 %"),
how often the user had to burn the remainder ("Tu as brûlé le reste avant le reset 1 semaine
sur 4, en moyenne 35 points", windows with `fillup_pts >= 2`), the share of consumption made
outside this machine, and, for the next cheaper plan when it does
not fit, when it would have blocked. `value_usd_30d` = local cost over the last 30 days;
`roi = value_usd_30d * usd_to_eur / price_eur`.

## 10. Backtest and tuning (`backtest.rs`)

Rolling origin. For every complete grid window `k` whose final demand is known (a reading within
6 hours of its end; how many of its hours readings cover does not matter, the points between two
readings add up exactly), not capped, and with at least 2 earlier candidates, and for each
checkpoint offset in {6, 24, 48, 72, 96, 120, 144} hours:
build the forecast from windows before `k` plus the data of `k` up to the checkpoint (500 draws)
and compare with the actual organic demand at the end (section 4.1). A window with an off-cycle
reset inside is scored at the checkpoints after its last reset, on the meter that restarted
(`U = D - given_back`, target = organic demand - `given_back`). Baselines at the same checkpoints: `linear`
(`D / elapsed_frac`) and `typical` (median demand of earlier windows).

`Accuracy.rows`: per offset, MAE and bias of `p50`, coverage of `[p10, p90]`, baseline MAEs, `n`.
`skill_vs_linear` at 72 h. `Forecast.expected_abs_error` = MAE interpolated at the current offset
(`None` with fewer than 3 evaluated windows).

`tune()`: grid `kappa` in {5, 10, 15, 25, 40}, `sim_sigma` in {0.6, 1.0, 1.6}, `noise_scale` in
{0.6, 1.0, 1.5}, `recency_tau` in {6, 10, 20}, `eta` in {-0.6, -0.3, 0, 0.3, 0.6, 1.0}; minimise
the mean pinball loss at quantiles 0.1, 0.5 and 0.9 over all checkpoints; needs at least 5
evaluable windows. With `eta = 0` `kappa` has no effect, so only the default `kappa` is visited
there (702 grid points instead of 810), and `eta = 0` is visited first: at equal loss the
neutral value is kept. The default hyper-parameters stay unless a grid point lowers the loss by
at least 2 %. `compute()` uses `config.tuned` when present and only runs the evaluation, never
the grid search.

Cost: everything of a checkpoint that does not depend on the hyper-parameters (`C_w`, `R_w`, the
intensity ratios, the parts of the weights) is computed once, the analog picked by each draw is
reused for a pair (`sim_sigma`, `recency_tau`), the noise factors for a spread, and the three
quantiles come from a selection instead of a sort.

## 11. Advice (`advice.rs`, `fmt_fr.rs`)

Evaluate each meter, keep the most severe. Ties go to the primary meter, except for `will_hit`
and `may_hit`, where the meter with the earliest `hit_ts_p50` is named (a scoped meter projected
from its parent can hit first). Estimated meters (no sample of their own) only raise ranks 3 to
5. The mode proposed for a scoped meter is the first `ok` row that does not count against it
(another family).

Day plan in the advice (the advised meter's `days`). When days from today on are declared, the
sentence that gives the projection says so: "À ton rythme habituel, samedi et dimanche à fond,
tu demanderais…", "…, absent lundi, mardi et mercredi, …" (both joined by "et"; more than four
days of a kind: "5 jours à fond", "absent 5 jours"; today is "aujourd'hui"); `under_use` and
`on_track` put it in brackets after "Projection". Two actions come from the plan:

- the budget adapts: with `over = today_spent_pts - planned_pts` of today, and `was` / `now` the
  mean `planned_pts` / `budget_pts` of the future days that are not away: when `over >= 1` and
  `now <= was - 0.5`, "Tu as dépassé de {over} points aujourd'hui : les jours suivants passent en
  moyenne de {was} à {now} points"; when `over < 0` and the future budgets exceed their planned
  values by at least 1 point in total, "Tu as {that total} points d'avance : {demain | jour}
  passe à {its budget}" (the next day that is not away);
- intense days from today on with at least 1 point of room: "{Samedi et dimanche} à fond : tu
  peux y mettre {sum of their budgets, the remaining one for today} points".

They are inserted, in that order, after "Réduis ton rythme" and "Mode conseillé" for `will_hit`
and `may_hit`, after the throttle and the mode for `under_use`, and are the actions of
`on_track`. `limit_reached` and `burn_before_reset` do not use them.

| rank | code | condition | tone |
|---|---|---|---|
| 5 | `limit_reached` | outcome `blocked` | danger |
| 4 | `will_hit` | outcome `will_block` | danger |
| 3 | `may_hit` | outcome `may_block` | warn |
| 2 | `burn_before_reset` | reset within 24 h and `waste_pts_p50 >= 5` | opportunity |
| 1 | `under_use` | `waste_pts_p50 >= 8` | opportunity |
| 0 | `full_use` | outcome `full` | ok |
| 0 | `on_track` | otherwise | ok |

`no_data` (info) when no meter has a sample. Titles are short, bodies one or two sentences, at most
three actions, all in French, informal "tu". Templates:

- `limit_reached`: "Limite atteinte · {label}" / "Tu es à 100 %. Reset {relatif} ({absolu})." /
  action: "Passe sur {mode de repli} en attendant".
- `will_hit`: "100 % atteint {jour} vers {heure}" / "À ton rythme habituel tu demanderais {p50} %
  d'ici le reset (entre {p10} et {p90})." plus "Au rythme des dernières 24 h, 100 % {dans …}."
  only when `runway_days_recent` exists, falls before the reset and tells another story than
  the usual rhythm (`runway_days_usual` is None, or the two differ by more than
  `max(0.5 day, 25 % of runway_days_usual)`) / actions (at most three, in this order): "Réduis
  ton rythme de {(1 - throttle)} %", "Mode conseillé : {recommended}", the day-plan actions,
  "Maximum : {max_pts_per_day} points par jour jusqu'à {jour du reset}" (at least a day left),
  "Budget pour aujourd'hui : {today_budget} points".
- `may_hit`: "Risque d'être bloqué : {p_block} %" with the same body and actions.
- `full_use`: "Tu finis pile à 100 %" / "À ton rythme tu atteins 100 % {jour} vers {heure}, juste
  avant le reset ({absolu}) : tout ton quota est utilisé, continue." / action on the last day:
  "Encore {100 - U} points à utiliser : environ {n} par heure jusqu'au reset". At 100 already:
  "100 % utilisés, reset {relatif}".
- A limit reset used in the window opens the body of every code but `limit_reached` and the
  already full `full_use`: "Reset utilisé {jour} vers {heure} : ton compteur est reparti de zéro."
- `burn_before_reset`: "{100 - U} points à utiliser avant {absolu}" / "À ton rythme tu en
  utiliserais environ {p50 - U} : {waste} seraient perdus au reset. Vise 100 %." / action:
  "Il faut environ {needed} points par heure : {n} sessions {mode} en parallèle jusqu'au reset".
- `under_use`: "Tu vas laisser environ {waste} % inutilisés" / "Projection en fin de semaine :
  {p50} % (entre {p10} et {p90})." / actions: "Tu peux consommer {throttle}× ton rythme
  habituel", "Mode conseillé : {recommended}", the day-plan actions, "Tu peux dépenser environ
  {max_pts_per_day} points par jour jusqu'à {jour}" (when there is room and at least a day
  left), the mix sentence.
- `on_track`: "Bon rythme" / "Projection : {p50} % en fin de semaine (entre {p10} et {p90}).
  Reset {relatif}."

An action must never push another meter over its target (the mode verdicts encode that): when the
Fable-scoped meter is the tight one, boosts are proposed on other families. Formatting: decimal
comma, a no-break space before `%`, "plus de 200 %" above 200, "point" in the singular below 2
("1,5 point") in the sentences about budgets, weekdays and months in French, relative times such
as "dans 6 j 23 h", absolute times such as "jeudi 19 nov. à 21 h".

## 12. Tests and acceptance

Build a synthetic generator (`synth.rs`, test-only or behind a `synth` feature): weeks made of an
hourly activity profile, two regimes, log-normal weekly intensity, a known `beta` per family,
meter samples rounded to integers every 15 min with random multi-hour gaps, a configurable share
of non-local consumption, off-cycle resets and last-minute fill-ups.

1. Rates: pooled `beta` recovered within 15 % with 40 % of the points being non-local; per-family
   within 25 % when identifiable; stage B rejected when families are collinear.
2. Demand series: an off-cycle reset in the middle of a week does not change that week's demand;
   a 20-hour sample gap is redistributed without creating or losing points.
3. Regimes: alternating busy and free weeks are separated; the current-window posterior passes 0.8
   after two weekdays.
4. Forecast: over 30 generated weeks, coverage of `[p10, p90]` between 0.65 and 0.92, and MAE at
   72 h lower than the linear baseline, with the default hyper-parameters (`eta = 0`). With only
   3 weeks of history the output is still sane (method `analog` or `linear`, confidence `low`,
   ordered quantiles). `eta` moves the projection of a hot week both ways.
5. Invariants on every output: quantiles ordered and at least `U`; fan monotone in time; the ideal
   curve ends at the target; series lengths as documented; every number finite; the days of the
   plan are contiguous, today's remaining budget and the future budgets add up to `T - U`, the
   planned budgets from today on add up to `T - U0`, past days have `planned_pts = budget_pts`.
6. Edge cases: no meters; no samples; one sample; no hours; a window that has just reset; a meter
   at 100; `now` past `resets_at`; duplicated and unordered samples; a small decrease without a
   reset; a daylight-saving week; a history made only of capped windows; a scoped meter with no
   sample of its own (estimated from its parent's rate, forecast method `parent`).
7. Determinism: two calls give identical JSON.
8. Performance (release): `compute` under 150 ms with 26 windows, `tune` under 3 s. The test
   takes the best of five `compute` runs: a single sample measures the load of the machine.
9. Day modes and budget: an intense weekend raises the projection and takes budget from the
   other days; days away lower it and free budget; an intense day that is usually idle still
   gets a real budget; a single day away does not make an away week; overspending today lowers
   the following days and the advice says so, spending less frees points; the pace of the last
   24 hours is absent during the first day of a window; a window with an off-cycle reset weighs
   half; marking future days leaves every past day's budget, planned value, end-of-day budget
   and status unchanged; a past week whose weekend was declared intense (points doubled) or
   away (no points) forecasts like the same week at its normal rhythm, and past weeks declared
   intense lower the projection.
10. After a limit reset: reaching 100 % within `late` of the end is `full`, never an alarm, and
   `p_block` is 0 there; the days before the reset are `ok`, the reset day had two allowances, each
   later morning's budget starts from the meter of that morning; a reset week is only scored after
   its reset; the cost of an away day follows the weeks that had some.

Also provide `examples/compute.rs`: reads an `EngineInput` JSON file and prints the `EngineOutput`
JSON, so the core's `cld debug engine-input` dump can be replayed, and `examples/backtest.rs`,
which prints the accuracy table for such a dump.
