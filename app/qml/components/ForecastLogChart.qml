import QtQuick
import Cadence
import "charts.js" as C

// How the forecast of one window evolved: band p10–p90, p50, the meter itself and the final value.
Item {
    id: chart
    property var log: null      // forecast-log document
    implicitHeight: 220
    readonly property var pts: log && log.points ? log.points : []
    readonly property real t0: log ? log.window_start : 0
    readonly property real t1: log ? log.window_end : 1
    readonly property real padL: 48
    readonly property real padR: 14
    readonly property real padT: 14
    readonly property real padB: 28
    readonly property real yMax: {
        let m = 100
        for (const p of pts) m = Math.max(m, p.p90)
        return Math.ceil((m + 4) / 20) * 20
    }
    function xOf(t) { return padL + (t - t0) / Math.max(1, t1 - t0) * (width - padL - padR) }
    function yOf(v) { return padT + (1 - v / yMax) * (height - padT - padB) }
    onLogChanged: cv.requestPaint()
    onWidthChanged: cv.requestPaint()
    onHeightChanged: cv.requestPaint()
    Connections { target: Theme; function onDarkChanged() { cv.requestPaint() } }
    Canvas {
        id: cv
        anchors.fill: parent
        onPaint: {
            const ctx = getContext("2d")
            ctx.reset()
            if (chart.width < 50 || chart.pts.length < 1) return
            const W = chart.width, bot = chart.height - chart.padB
            ctx.font = "11px Inter"
            ctx.textAlign = "right"
            for (let v = 0; v <= chart.yMax; v += 50) {
                const y = Math.round(chart.yOf(v)) + 0.5
                ctx.strokeStyle = C.css(v === 100 ? Theme.danger : Theme.border, v === 100 ? 0.55 : 1)
                ctx.lineWidth = 1
                ctx.beginPath(); ctx.moveTo(chart.padL, y); ctx.lineTo(W - chart.padR, y); ctx.stroke()
                ctx.fillStyle = C.css(Theme.text3)
                ctx.fillText(v === 100 ? Fmt.pct(100) : String(v), chart.padL - 8, y + 4)
            }
            const ds = [chart.t0].concat(Fmt.dayStarts(chart.t0, chart.t1)).concat([chart.t1])
            ctx.textAlign = "center"
            for (let i = 0; i < ds.length - 1; i++) {
                const xa = chart.xOf(ds[i]), xb = chart.xOf(ds[i + 1])
                if (i > 0) {
                    ctx.strokeStyle = C.css(Theme.border, 0.8)
                    ctx.beginPath(); ctx.moveTo(Math.round(xa) + 0.5, chart.padT); ctx.lineTo(Math.round(xa) + 0.5, bot); ctx.stroke()
                }
                if (xb - xa > 26) {
                    ctx.fillStyle = C.css(Theme.text3)
                    ctx.fillText(Fmt.weekday((ds[i] + ds[i + 1]) / 2), (xa + xb) / 2, bot + 18)
                }
            }
            const p = chart.pts
            ctx.fillStyle = C.css(Theme.accent, Theme.dark ? 0.17 : 0.12)
            ctx.beginPath()
            ctx.moveTo(chart.xOf(p[0].ts), chart.yOf(p[0].p90))
            for (const q of p) ctx.lineTo(chart.xOf(q.ts), chart.yOf(q.p90))
            for (let i = p.length - 1; i >= 0; i--) ctx.lineTo(chart.xOf(p[i].ts), chart.yOf(p[i].p10))
            ctx.closePath(); ctx.fill()
            ctx.lineJoin = "round"
            ctx.strokeStyle = C.css(Theme.accent); ctx.lineWidth = 2
            ctx.beginPath()
            p.forEach((q, i) => i === 0 ? ctx.moveTo(chart.xOf(q.ts), chart.yOf(q.p50)) : ctx.lineTo(chart.xOf(q.ts), chart.yOf(q.p50)))
            ctx.stroke()
            ctx.strokeStyle = C.css(Theme.text2, 0.9); ctx.lineWidth = 1.5
            ctx.beginPath()
            p.forEach((q, i) => i === 0 ? ctx.moveTo(chart.xOf(q.ts), chart.yOf(q.used)) : ctx.lineTo(chart.xOf(q.ts), chart.yOf(q.used)))
            ctx.stroke()
            if (chart.log.final_pct !== null && chart.log.final_pct !== undefined) {
                const y = chart.yOf(chart.log.final_pct)
                ctx.strokeStyle = C.css(Theme.ok); ctx.lineWidth = 1.5; ctx.setLineDash([5, 4])
                ctx.beginPath(); ctx.moveTo(chart.padL, y); ctx.lineTo(W - chart.padR, y); ctx.stroke()
                ctx.setLineDash([])
                ctx.fillStyle = C.css(Theme.ok)
                ctx.textAlign = "right"
                ctx.font = "600 11px Inter"
                ctx.fillText(qsTr("final %1").arg(Fmt.pct(chart.log.final_pct)), W - chart.padR, y - 6)
            }
        }
    }
}
