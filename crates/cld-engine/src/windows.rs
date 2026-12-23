//! Resets and segments of a meter (spec section 1).
//!
//! Variant versus the spec, kept on purpose: when a reset is detected between two samples and
//! neither sample carries a usable `resets_at`, the reset is placed on the grid boundary
//! (`A - kW`) lying between them when there is one, instead of on the later sample. With the
//! Desktop history (no `resets_at` at all, machine asleep across the Thursday reset) this puts
//! the reset at the real slot and keeps the points of the new week inside the right grid window.
//!
//! Detail: a change of `resets_at` between two samples marks a reset only when the old window
//! end has passed by the later sample or the meter fell; when the slot itself moves (as it did
//! in October) the window end changes while the meter keeps counting, and a reset there would
//! count the current value a second time as new demand.
//!
//! Limit resets. Claude lets the user spend a granted reset by hand ("Reset for free"): the
//! weekly slot does not move, the meter falls at once. A weekly reset puts it back to zero; a
//! scoped one (Fable) gives back only the share spent on those models, so the all-models meter
//! falls to what the other models used. Such a fall off the slot is a reset when a second fresh
//! reading agrees with it and the meter does not jump straight back (a late reading does). What
//! remains on the meter after a scoped reset was consumed before it: the new segment starts
//! from that remainder (`Segment::base`), not from zero.

use crate::types::MeterInput;

/// Consecutive samples further apart than this are a gap.
pub(crate) const GAP_S: i64 = 2700;

#[derive(Clone, Debug)]
pub(crate) struct Clean {
    pub ts: i64,
    pub pct: f64,
    pub resets_at: Option<i64>,
    /// Re-sent from the cache of an idle session (source `mod_idle`): may describe an older
    /// state of the meter than its timestamp says.
    pub idle: bool,
    /// Read by Claude Desktop from the account itself (`desktop_history`), never from a cache.
    pub direct: bool,
    /// A fall off the weekly slot that the following readings confirm (a limit reset).
    pub fall: bool,
}

/// One reset of a meter.
#[derive(Clone, Debug)]
pub(crate) struct ResetEv {
    pub ts: i64,
    /// Meter value before the reset.
    pub from: f64,
    /// What remained on the meter right after it (0 for a full reset).
    pub to: f64,
    /// Everything was given back (as opposed to a model's share).
    pub full: bool,
    /// On the weekly slot (or announced by the meter's own window end).
    pub scheduled: bool,
}

/// A scoped meter (a share of this one) as a witness of what a fall gave back.
pub(crate) struct ScopedHint {
    /// Allowance of the scoped meter as a fraction of this meter's.
    pub share: f64,
    /// Its cleaned readings.
    pub samples: Vec<(i64, f64)>,
}

#[derive(Clone, Debug)]
pub(crate) struct Interval {
    pub t0: i64,
    pub t1: i64,
    pub v0: f64,
    pub v1: f64,
    pub gap: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Segment {
    /// Reset time that opened the segment (first sample time when unknown).
    pub start: i64,
    pub known_start: bool,
    /// Next reset, if any.
    pub end: Option<i64>,
    /// Meter value the segment starts from: 0 after a full reset, the remainder after a scoped
    /// one. Points of the segment are counted above it.
    pub base: f64,
    /// Samples with the running maximum applied.
    pub samples: Vec<(i64, f64)>,
    pub intervals: Vec<Interval>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Timeline {
    pub samples: Vec<Clean>,
    pub resets: Vec<i64>,
    /// The same resets with what they did to the meter.
    pub events: Vec<ResetEv>,
    pub segments: Vec<Segment>,
    /// End of the current window (`A`).
    pub anchor: i64,
    /// True when the grid is known (declared or inferred anchor).
    pub anchored: bool,
    /// The declared reset is in the past and no sample was seen after it.
    pub stale_anchor: bool,
}

fn priority(src: &str) -> u8 {
    match src {
        "mod" => 0,
        "api" => 1,
        "statusline" => 2,
        "cli_cache" => 3,
        "desktop_history" => 4,
        s if s.starts_with("import:") => 5,
        "mod_idle" => 7,
        _ => 6,
    }
}

/// Sort, drop unusable samples, and keep one sample per timestamp (best source, then last).
pub(crate) fn clean(m: &MeterInput, now: i64) -> Vec<Clean> {
    let mut v: Vec<(i64, u8, usize, f64, Option<i64>)> = m
        .samples
        .iter()
        .enumerate()
        .filter(|(_, s)| s.pct.is_finite() && s.ts <= now && s.ts > 0)
        .map(|(i, s)| {
            (s.ts, priority(&s.source), i, s.pct.clamp(0.0, 1000.0), s.resets_at.filter(|r| *r > 0))
        })
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then(b.2.cmp(&a.2)));
    let mut out: Vec<Clean> = Vec::with_capacity(v.len());
    for (ts, pr, _, pct, ra) in v {
        if out.last().is_some_and(|l| l.ts == ts) {
            continue;
        }
        out.push(Clean { ts, pct, resets_at: ra, idle: pr == 7, direct: pr == 4, fall: false });
    }
    // the weekly slot as far as the readings know it: a fall across it is the scheduled reset
    let grid = m.resets_at.filter(|r| *r > 0).or_else(|| out.iter().rev().find_map(|s| s.resets_at));
    drop_stale(out, m.window_s, grid)
}

/// Window of the look-ahead that decides whether a fall of the meter is a stale reading.
const STALE_LOOKAHEAD_S: i64 = 12 * 3600;
/// A reading at least this long after a fall, still below the old level, confirms it.
const CONFIRM_S: i64 = 240;

/// Smallest fall off the weekly slot that can be a limit reset. Below it a decrease is noise
/// (two sources rounding differently) and the running maximum of the segment absorbs it.
fn fall_min(p: f64) -> f64 {
    f64::max(3.0, 0.08 * p)
}

/// A fall large enough to be read as a reset wherever it happens.
fn big_fall(p: f64, c: f64) -> bool {
    c <= p - f64::max(2.0, 0.3 * p)
}

/// The meter is back to about nothing. What little it shows was consumed since: at full speed a
/// few points go by between two polls.
fn emptied(p: f64, c: f64) -> bool {
    p >= 20.0 && c <= 5.0
}

/// Removes readings that describe an older state of the meter than the samples around them,
/// and flags the falls that are limit resets.
///
/// Several Claude sessions push the meter at once, and an idle one keeps re-sending the value
/// it cached hours ago (seen on the real history: one session repeating 14 % every 10 minutes
/// while the meter climbed from 14 to 40 %). Interleaved, those readings form a saw-tooth that
/// the reset detection read as dozens of resets, each re-counting the whole week as new demand
/// (a week "at 1 412 %"). The rules:
/// - a reading whose own `resets_at` is already past describes a window that has ended;
/// - a reading naming another window end than the readings around it (another account) is
///   ignored;
/// - a reading flagged idle (`mod_idle`: re-sent from a session's cache) is kept only when it
///   agrees with the level the fresh readings show, within one point;
/// - a fall across the weekly slot (or announced by the reading's own window end) is the
///   scheduled reset;
/// - any other fall of at least `fall_min` is a limit reset used by hand, provided a later fresh
///   reading confirms the lower level and the meter does not jump straight back to the old one
///   within 12 hours (a night). A real reset is followed by a gradual climb, a late reading by
///   an immediate return. The last reading of the series cannot be confirmed yet: it waits for
///   the next one, so a reset is followed one reading late rather than on a single odd value.
///   One case needs no second reading: Claude Desktop, which asks the account and not a cache,
///   shows the meter emptied (on the real history, its 13 falls in 2 460 weekly readings were all resets).
fn drop_stale(v: Vec<Clean>, w: i64, grid: Option<i64>) -> Vec<Clean> {
    let expired = |s: &Clean| s.resets_at.is_some_and(|r| r + 120 < s.ts) && s.pct > 0.5;
    let same_window = |a: &Clean, b: &Clean| match (a.resets_at, b.resets_at) {
        (Some(x), Some(y)) => (x - y).abs() <= 1800,
        _ => true,
    };
    let mut out: Vec<Clean> = Vec::with_capacity(v.len());
    // `resets_at` of the last reading that carries one (stale readings included: they name the
    // right window, only their value is old)
    let mut prev_ra: Option<i64> = None;
    for i in 0..v.len() {
        let c = &v[i];
        if expired(c) {
            continue;
        }
        // A reading that names another window end than the readings before and after it
        // (another account, or a cache from another slot) says nothing about this meter.
        if let (Some(pr), Some(cr)) = (prev_ra, c.resets_at) {
            if (pr - cr).abs() > 1800 && pr > c.ts {
                let next_ra = v[i + 1..].iter().take_while(|s| s.ts <= c.ts + 12 * 3600).find_map(|s| s.resets_at);
                if next_ra.is_some_and(|r| (r - pr).abs() <= 1800) {
                    continue;
                }
            }
        }
        if c.resets_at.is_some() {
            prev_ra = c.resets_at;
        }
        let mut c = c.clone();
        if let Some(p) = out.last() {
            if c.idle && (c.pct - p.pct).abs() > 1.0 {
                continue;
            }
            let fall = p.pct - c.pct;
            if big_fall(p.pct, c.pct) || fall >= fall_min(p.pct) {
                let slot = w > 0 && grid.is_some_and(|a| boundary_in(a, w, p.ts, c.ts).is_some());
                let announced =
                    matches!((p.resets_at, c.resets_at), (Some(x), Some(y)) if (x - y).abs() > 1800 && x <= c.ts + 60);
                if !(slot || announced) {
                    let back = p.pct - f64::max(2.0, 0.25 * fall);
                    let mut between_max = c.pct;
                    let (mut rebound, mut confirmed) = (false, c.direct && emptied(p.pct, c.pct));
                    for s in v[i + 1..].iter().take_while(|s| s.ts <= c.ts + STALE_LOOKAHEAD_S) {
                        if expired(s) || s.idle {
                            continue;
                        }
                        if s.pct >= back && same_window(s, &c) {
                            rebound = between_max <= c.pct + f64::max(1.0, 0.25 * fall);
                            break;
                        }
                        between_max = between_max.max(s.pct);
                        if s.ts >= c.ts + CONFIRM_S {
                            confirmed = true;
                        }
                    }
                    if rebound || !confirmed {
                        continue;
                    }
                    c.fall = true;
                }
            }
        }
        out.push(c);
    }
    out
}

/// Largest grid boundary `a + k w` that is `<= t`.
pub(crate) fn boundary_le(a: i64, w: i64, t: i64) -> i64 {
    a + (t - a).div_euclid(w) * w
}

fn boundary_in(a: i64, w: i64, t0: i64, t1: i64) -> Option<i64> {
    let b = boundary_le(a, w, t1);
    if b > t0 {
        Some(b)
    } else {
        None
    }
}

/// What a fall off the slot between `p` and `c` left on the meter, read from a scoped meter
/// that was reset at the same time: a scoped reset gives back `share x its value`, a full one
/// everything. None when no scoped meter saw the fall, or when it was a full reset.
fn scoped_remainder(scoped: &[ScopedHint], p: &Clean, c: &Clean) -> Option<f64> {
    for h in scoped {
        if !(h.share.is_finite() && h.share > 0.0) {
            continue;
        }
        let before = h.samples.iter().rev().find(|s| s.0 <= p.ts + 300).filter(|s| s.0 >= p.ts - 6 * 3600);
        let after = h.samples.iter().find(|s| s.0 >= c.ts - 300).filter(|s| s.0 <= c.ts + 6 * 3600);
        if let (Some(b), Some(a)) = (before, after) {
            if b.1 >= 2.0 && a.1 <= 0.3 * b.1 {
                let rest = p.pct - h.share * b.1;
                if rest > 1.0 && rest <= c.pct + 1.5 {
                    return Some(rest.min(c.pct));
                }
            }
        }
    }
    None
}

/// Off the slot, whether everything was given back although the later reading is not at zero:
/// the meter was emptied, or it fell by more than a scoped reset can give back (`share x 100`).
fn full_reset(scoped: &[ScopedHint], p: f64, c: f64) -> bool {
    let most = scoped.iter().map(|h| 100.0 * h.share).fold(0.0, f64::max);
    emptied(p, c) || (most > 0.0 && c <= 20.0 && p - c > most + 3.0)
}

/// A reset while the timeline is built: its time, the start of the interval holding the points
/// that follow it, what was left on the meter, the value before, and whether it is the slot's.
#[derive(Clone, Copy)]
struct Rs {
    t: i64,
    t0: i64,
    base: f64,
    from: f64,
    scheduled: bool,
}

pub(crate) fn build(m: &MeterInput, w: i64, now: i64, scoped: &[ScopedHint], warn: &mut Vec<String>) -> Timeline {
    let samples = clean(m, now);
    let label = if m.label.is_empty() { m.key.as_str() } else { m.label.as_str() };

    // ---- anchor
    let declared =
        m.resets_at.filter(|r| *r > 0).or_else(|| samples.iter().rev().find_map(|s| s.resets_at));
    let mut anchor: Option<i64> = None;
    let mut past_declared: Option<i64> = None;
    if let Some(a0) = declared {
        let mut a = a0;
        if a <= now {
            past_declared = Some(a0);
            a = a0 + ((now - a0).div_euclid(w) + 1) * w;
        }
        if a - now > w {
            a -= (a - now - 1).div_euclid(w) * w;
        }
        anchor = Some(a);
    }

    // ---- resets between consecutive samples
    let mut resets: Vec<Rs> = Vec::new();
    let sched = |t: i64, from: f64| Rs { t, t0: t, base: 0.0, from, scheduled: true };
    for i in 1..samples.len() {
        let (p, c) = (&samples[i - 1], &samples[i]);
        let big = big_fall(p.pct, c.pct);
        let drop = big || c.fall;
        // A changed window end is a reset only if the old end has passed (or the meter fell):
        // when the slot itself moves, the window end changes while the meter keeps counting.
        let ra_change = matches!((p.resets_at, c.resets_at), (Some(x), Some(y)) if (x - y).abs() > 1800)
            && (drop || c.pct < p.pct - 0.5 || p.resets_at.is_some_and(|x| x <= c.ts + 60));
        if !(ra_change || drop) {
            continue;
        }
        let earlier = match (p.resets_at, c.resets_at) {
            (Some(x), Some(y)) => Some(x.min(y)),
            (Some(x), None) | (None, Some(x)) => Some(x),
            _ => None,
        };
        if let Some(e) = earlier.filter(|e| *e > p.ts && *e <= c.ts) {
            // Several slots may lie between two readings (a meter unread for weeks): what the
            // later one shows was consumed since the last of them.
            let last_slot = anchor.map(|a| boundary_le(a, w, c.ts)).filter(|b| *b > e);
            resets.push(sched(last_slot.unwrap_or(e), p.pct));
        } else if let Some(b) = anchor.and_then(|a| boundary_in(a, w, p.ts, c.ts)) {
            resets.push(sched(b, p.pct));
        } else {
            // Off the slot: a limit reset used by hand. What the meter shows right after it is
            // what the reset left (nothing for a full reset, the other models' share for a
            // scoped one), plus what was consumed since. Two readings close together leave no
            // room for new usage; across a sampling gap a scoped meter tells, and without one
            // a large fall is read as a full reset followed by new usage.
            let base = match scoped_remainder(scoped, p, c) {
                Some(rest) => rest,
                None if full_reset(scoped, p.pct, c.pct) => 0.0,
                None if c.ts - p.ts <= GAP_S || !big => c.pct,
                None => 0.0,
            };
            resets.push(Rs { t: c.ts, t0: p.ts, base, from: p.pct, scheduled: false });
        }
    }

    // ---- every known `resets_at` in the past is a reset
    let mut ras: Vec<i64> = samples.iter().filter_map(|s| s.resets_at).filter(|r| *r <= now).collect();
    ras.sort_unstable();
    ras.dedup_by(|a, b| (*a - *b).abs() <= 1800);
    for r in ras {
        if resets.iter().any(|x| (x.t - r).abs() <= 1800) {
            continue;
        }
        if let Some(i) =
            samples.iter().rposition(|s| s.resets_at.is_some_and(|x| (x - r).abs() <= 1800))
        {
            if samples[i].ts < r && samples.get(i + 1).is_none_or(|n| n.ts >= r) {
                resets.push(sched(r, samples[i].pct));
            }
        }
    }
    let mut stale_anchor = false;
    if let Some(r) = past_declared {
        let before = samples.iter().rev().find(|s| s.ts < r);
        let after = samples.iter().find(|s| s.ts >= r);
        stale_anchor = after.is_none();
        if !resets.iter().any(|x| (x.t - r).abs() <= 1800) {
            let ok = match (before, after) {
                (Some(_), None) => true,
                (Some(b), Some(a)) => a.pct < b.pct - 0.5 || a.pct <= 5.0,
                _ => false,
            };
            if ok {
                resets.push(sched(r, before.map(|b| b.pct).unwrap_or(0.0)));
            }
        }
        if stale_anchor {
            warn.push(tr!(
                "{label} : l'heure de reset annoncée est dépassée et aucune mesure n'a suivi ; fenêtre avancée",
                "{label}: the announced reset time has passed and no reading followed; window moved forward"
            ));
        }
    }
    resets.sort_by_key(|r| (r.t, r.t0));
    resets.dedup_by(|a, b| (a.t - b.t).abs() <= 60);

    // ---- no anchor: phase from drops about a multiple of W apart
    if anchor.is_none() && resets.len() >= 2 {
        let times: Vec<i64> = resets.iter().map(|r| r.t).collect();
        let mut support: Vec<usize> = Vec::new();
        for i in 0..times.len() {
            let ok = (0..times.len()).any(|j| {
                if i == j {
                    return false;
                }
                let d = (times[i] - times[j]).abs();
                let k = (d as f64 / w as f64).round() as i64;
                k >= 1 && (d - k * w).abs() <= 3600
            });
            if ok {
                support.push(i);
            }
        }
        if support.len() >= 2 {
            let r_ref = times[support[support.len() - 1]];
            let devs: Vec<f64> = support
                .iter()
                .map(|&i| {
                    let d = (times[i] - r_ref).rem_euclid(w);
                    (if d > w / 2 { d - w } else { d }) as f64
                })
                .collect();
            let phase = r_ref + crate::util::median(&devs).round() as i64;
            anchor = Some(phase + ((now - phase).div_euclid(w) + 1) * w);
            warn.push(tr!(
                "{label} : heure de reset déduite des remises à zéro observées",
                "{label}: reset time inferred from the observed resets to zero"
            ));
            // re-place resets whose exact time was unknown
            if let Some(a) = anchor {
                for r in resets.iter_mut() {
                    if r.t0 < r.t {
                        if let Some(b) = boundary_in(a, w, r.t0, r.t) {
                            *r = sched(b, r.from);
                        }
                    }
                }
            }
        }
    }
    let anchored = anchor.is_some();
    let a = match anchor {
        Some(a) => a,
        None => {
            let base = resets.last().map(|r| r.t).or(samples.first().map(|s| s.ts)).unwrap_or(now);
            let mut a = base + w;
            if a <= now {
                a = base + ((now - base).div_euclid(w) + 1) * w;
            }
            a
        }
    };

    // ---- segments
    let mut segs: Vec<Segment> = Vec::new();
    if !samples.is_empty() {
        let first_ts = samples[0].ts;
        // (start, start of the interval holding the first points, known start, base)
        let mut starts: Vec<(i64, i64, bool, f64)> = Vec::new();
        match resets.iter().rev().find(|r| r.t <= first_ts) {
            Some(r) => starts.push((r.t, r.t0.min(r.t), true, r.base)),
            None if anchored => {
                let b = boundary_le(a, w, first_ts);
                starts.push((b, b, true, 0.0));
            }
            None => starts.push((first_ts, first_ts, false, 0.0)),
        }
        let s0 = starts[0].0;
        for r in &resets {
            if r.t > s0 {
                starts.push((r.t, r.t0, true, r.base));
            }
        }
        let mut p = 0usize;
        while p < samples.len() && samples[p].ts < s0 {
            p += 1;
        }
        for si in 0..starts.len() {
            let st = starts[si];
            let end = starts.get(si + 1).map(|x| x.0);
            let mut ss: Vec<(i64, f64)> = Vec::new();
            while p < samples.len() && end.is_none_or(|e| samples[p].ts < e) {
                ss.push((samples[p].ts, samples[p].pct));
                p += 1;
            }
            let mut mx = f64::NEG_INFINITY;
            for s in ss.iter_mut() {
                mx = mx.max(s.1);
                s.1 = mx;
            }
            let mut iv = Vec::with_capacity(ss.len());
            let seg_base = ss.first().map(|f| st.3.min(f.1)).unwrap_or(0.0).max(0.0);
            if let Some(&(t1, v1)) = ss.first() {
                if st.2 {
                    let t0 = st.1.min(t1);
                    iv.push(Interval { t0, t1, v0: seg_base, v1, gap: t1 - t0 > GAP_S });
                }
            }
            for q in ss.windows(2) {
                iv.push(Interval {
                    t0: q[0].0,
                    t1: q[1].0,
                    v0: q[0].1,
                    v1: q[1].1,
                    gap: q[1].0 - q[0].0 > GAP_S,
                });
            }
            segs.push(Segment { start: st.0, known_start: st.2, end, base: seg_base, samples: ss, intervals: iv });
        }
    }

    Timeline {
        samples,
        resets: resets.iter().map(|r| r.t).collect(),
        events: resets.iter().map(|r| ResetEv { ts: r.t, from: r.from, to: r.base, full: r.base <= 1.0, scheduled: r.scheduled }).collect(),
        segments: segs,
        anchor: a,
        anchored,
        stale_anchor,
    }
}

impl Timeline {
    pub fn last_reset_le(&self, t: i64) -> Option<i64> {
        self.resets.iter().rev().find(|r| **r <= t).copied()
    }

    /// Cumulative demand function across resets, as (time, cumulative points) knots.
    pub fn demand_knots(&self) -> Vec<(i64, f64)> {
        let mut out: Vec<(i64, f64)> = Vec::new();
        let mut base = 0.0;
        for seg in &self.segments {
            if seg.samples.is_empty() {
                continue;
            }
            if seg.known_start {
                let t0 = seg.intervals.first().map(|i| i.t0).unwrap_or(seg.start);
                if out.last().is_none_or(|l| l.0 < t0) {
                    out.push((t0, base));
                }
            }
            // points of the segment are counted above what the reset left on the meter
            let mut last = 0.0;
            for &(ts, v) in &seg.samples {
                let above = (v - seg.base).max(0.0);
                if out.last().is_some_and(|l| l.0 >= ts) {
                    // same instant as the previous knot: keep the larger cumulative value
                    if let Some(l) = out.last_mut() {
                        l.1 = l.1.max(base + above);
                    }
                } else {
                    out.push((ts, base + above));
                }
                last = above;
            }
            base += last;
        }
        out
    }
}
