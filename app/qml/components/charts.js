.pragma library

// Canvas helpers shared by the charts.

function css(c, a) {
    const al = (a === undefined ? 1 : a) * (c.a === undefined ? 1 : c.a)
    return "rgba(" + Math.round(c.r * 255) + "," + Math.round(c.g * 255) + "," + Math.round(c.b * 255) + "," + al.toFixed(3) + ")"
}

// Linear interpolation in a [[t, v, ...], ...] series sorted by t; column `col`. null outside.
function interp(series, t, col) {
    if (!series || series.length === 0) return null
    const c = col === undefined ? 1 : col
    if (t < series[0][0] || t > series[series.length - 1][0]) return null
    let lo = 0, hi = series.length - 1
    while (hi - lo > 1) {
        const mid = (lo + hi) >> 1
        if (series[mid][0] <= t) lo = mid; else hi = mid
    }
    const a = series[lo], b = series[hi]
    if (b[0] === a[0]) return a[c]
    const f = (t - a[0]) / (b[0] - a[0])
    return a[c] + (b[c] - a[c]) * f
}

// Last value at or before t (step), null before the first point.
function stepAt(series, t, col) {
    if (!series || series.length === 0 || t < series[0][0]) return null
    const c = col === undefined ? 1 : col
    let lo = 0, hi = series.length - 1
    if (t >= series[hi][0]) return series[hi][c]
    while (hi - lo > 1) {
        const mid = (lo + hi) >> 1
        if (series[mid][0] <= t) lo = mid; else hi = mid
    }
    return series[lo][c]
}

// A meter line cut at its resets ([{ts, from_pct, to_pct}], ascending): one run of points per
// stretch, each going up to the reset and starting again from what it left. The fall itself is
// not drawn: nothing was "un-consumed", the meter restarted.
function cutAtResets(series, resets, extend) {
    if (!series || !resets || resets.length === 0) return [series || []]
    const out = []
    let i = 0, run = []
    for (const r of resets) {
        while (i < series.length && series[i][0] < r.ts) run.push(series[i++])
        if (extend && run.length) run.push([r.ts, r.from_pct])
        out.push(run)
        run = extend ? [[r.ts, r.to_pct]] : []
    }
    while (i < series.length) run.push(series[i++])
    out.push(run)
    return out.filter(q => q.length > 0)
}

// What a forecast means for the user (`Forecast.outcome`): only "blocked", "will_block" and
// "may_block" are warnings; "full" is 100 % reached right before the reset, the best week there
// is. A dashboard written before that field existed falls back on the chance of reaching 100 %.
function outcome(f) {
    if (!f) return "unknown"
    if (f.outcome) return f.outcome
    return f.p_hit >= 0.5 ? "will_block" : (f.p_hit >= 0.2 ? "may_block" : "room")
}
function blocks(f) { const o = outcome(f); return o === "blocked" || o === "will_block" }
function blockRisk(f) { return !f ? 0 : (f.p_block !== undefined ? f.p_block : f.p_hit || 0) }

// Vertical mark of a reset between y0 and y1, with its label (one string per line) beside it,
// on the side that has room.
function resetMark(ctx, x, y0, y1, right, lines, color, halo) {
    const xr = Math.round(x) + 0.5
    ctx.strokeStyle = color
    ctx.lineWidth = 1.6
    ctx.setLineDash([3, 4])
    ctx.beginPath(); ctx.moveTo(xr, y0); ctx.lineTo(xr, y1); ctx.stroke()
    ctx.setLineDash([])
    ctx.font = "600 11px Inter"
    let w = 0
    for (const l of lines) w = Math.max(w, ctx.measureText(l).width)
    const left = xr + 8 + w > right
    ctx.textAlign = left ? "right" : "left"
    ctx.lineJoin = "round"
    for (let i = 0; i < lines.length; i++) {
        const tx = left ? xr - 8 : xr + 8, ty = y0 + 14 + i * 15
        ctx.lineWidth = 3.5
        ctx.strokeStyle = halo
        ctx.strokeText(lines[i], tx, ty)
        ctx.fillStyle = color
        ctx.fillText(lines[i], tx, ty)
    }
    ctx.font = "11px Inter"
}

function niceMax(v, floor) {
    const m = Math.max(floor === undefined ? 0 : floor, v)
    if (m <= 0) return 1
    const p = Math.pow(10, Math.floor(Math.log10(m)))
    for (const s of [1, 1.2, 1.5, 2, 2.5, 3, 4, 5, 6, 8, 10]) if (s * p >= m) return s * p
    return 10 * p
}

function roundRectTop(ctx, x, y, w, h, r) {
    const rr = Math.min(r, w / 2, h)
    ctx.beginPath()
    ctx.moveTo(x, y + h)
    ctx.lineTo(x, y + rr)
    ctx.arcTo(x, y, x + rr, y, rr)
    ctx.lineTo(x + w - rr, y)
    ctx.arcTo(x + w, y, x + w, y + rr, rr)
    ctx.lineTo(x + w, y + h)
    ctx.closePath()
}

// Top of the week chart's y-axis: at least 110, at most 140, and otherwise the next multiple of
// 10 above the highest of the observed line and the end-of-window p50. The forecast fan is clipped
// at the top edge instead of stretching the axis.
function weekYMax(actual, fan) {
    let m = 0
    for (const p of (actual || [])) m = Math.max(m, p[1])
    if (fan && fan.length) m = Math.max(m, fan[fan.length - 1][2])
    return Math.max(110, Math.min(140, Math.floor(m / 10) * 10 + 10))
}
