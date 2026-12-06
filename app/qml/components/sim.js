.pragma library

// "Et si…": a small what-if computed in the app from what the dashboard already says.

// Value of a cumulative [[ts, v], ...] curve at `t`, clamped to its ends.
function at(curve, t) {
    const n = curve.length
    if (n === 0) return 0
    if (t <= curve[0][0]) return curve[0][1]
    if (t >= curve[n - 1][0]) return curve[n - 1][1]
    let lo = 0, hi = n - 1
    while (hi - lo > 1) {
        const mid = (lo + hi) >> 1
        if (curve[mid][0] <= t) lo = mid; else hi = mid
    }
    const a = curve[lo], b = curve[hi]
    return b[0] === a[0] ? a[1] : a[1] + (b[1] - a[1]) * (t - a[0]) / (b[0] - a[0])
}

// Instant of [a, b] at which the curve has covered the fraction `g` of its rise over [a, b].
function timeAt(curve, a, b, g) {
    const va = at(curve, a), vb = at(curve, b)
    if (vb - va < 1e-9) return a + (b - a) * g
    const goal = va + (vb - va) * g
    let lo = a, hi = b
    for (let i = 0; i < 24; i++) {
        const mid = (lo + hi) / 2
        if (at(curve, mid) < goal) lo = mid; else hi = mid
    }
    return hi
}

// Day-equivalents left before the reset: an "away" day counts for nothing, an "intense" day
// twice, today for what is left of it (following the user's rhythm) and a day cut by the window
// bounds pro rata of its length.
function dayWeights(meter, now) {
    const ideal = (meter.series || {}).ideal || []
    const out = []
    if (!(meter.days || []).length && meter.window_end > now) {
        // no day plan (first run): the time left, as so many plain days
        return [{ day: { start: now, end: meter.window_end }, from: now, weight: (meter.window_end - now) / 86400 }]
    }
    for (const d of (meter.days || [])) {
        if (d.end <= now) continue
        const from = Math.max(d.start, now)
        const factor = d.mode === "away" ? 0 : (d.mode === "intense" ? 2 : 1)
        const whole = at(ideal, d.end) - at(ideal, d.start)
        const left = whole > 1e-9 ? (at(ideal, d.end) - at(ideal, from)) / whole
                                  : (d.end - from) / Math.max(1, d.end - d.start)
        out.push({ day: d, from: from, weight: factor * Math.min(1, (d.end - d.start) / 86400) * left })
    }
    return out
}

// Where `meter` lands at the end of its window when the user works `hoursPerDay` hours a day
// with `sessions` sessions in parallel, in a mode that costs `rate` points per session-hour.
// Inside a day the hours follow the user's own rhythm (the ideal pace curve), which gives the
// hour at which 100 % would be reached. What is consumed outside this machine is ignored.
// Returns { end, hit (unix seconds or null), sessionHours }.
function project(meter, rate, hoursPerDay, sessions, now) {
    const ideal = (meter.series || {}).ideal || []
    let u = meter.used_pct_est || 0
    let hit = u >= 100 ? now : null
    let sessionHours = 0
    for (const w of dayWeights(meter, now)) {
        const h = hoursPerDay * sessions * w.weight
        const add = h * rate
        if (hit === null && add > 0 && u + add >= 100)
            hit = timeAt(ideal, w.from, w.day.end, (100 - u) / add)
        u += add
        sessionHours += h
    }
    return { end: u, hit: hit, sessionHours: sessionHours }
}
