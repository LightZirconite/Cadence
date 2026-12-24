pragma ComponentBehavior: Bound
import QtQuick
import Cadence
import "charts.js" as C

// The week of one meter, kept to three things: the meter as measured (solid line), the forecast
// from now (dashed line, and a light band where the week will probably end), the 100 % limit.
// The ideal pace and the typical week are drawn only with `detailed: true`.
Item {
    id: chart
    property var meter: ({})
    property real now: Backend.now
    property color lineColor: Theme.accent
    property bool detailed: false
    readonly property color fcColor: Theme.opportunity
    implicitHeight: 280

    readonly property var series: meter.series || ({})
    readonly property real t0: meter.window_start || 0
    readonly property real t1: meter.window_end || 1
    readonly property var dayStarts: Fmt.dayStarts(t0, t1)
    readonly property real padL: 48
    readonly property real padR: 14
    // two rows of labels above the 100 % line when the moment of reaching it is shown
    readonly property var fc: meter.forecast || ({})
    readonly property bool blocks: C.blocks(fc)
    readonly property real padT: fc.hit_ts_p50 ? 36 : 22
    readonly property real padB: 30
    // The meter stops at 100 %: the chart does too.
    readonly property real yMax: 105
    // highest fan value, which may lie above the clipped axis
    readonly property real fanMax: {
        let m = 0
        for (const p of (series.fan || [])) m = Math.max(m, p[3])
        return m
    }
    function xOf(t) { return padL + (t - t0) / Math.max(1, t1 - t0) * (width - padL - padR) }
    function yOf(v) { return padT + (1 - v / yMax) * (height - padT - padB) }
    function tOf(x) { return t0 + (x - padL) / Math.max(1, width - padL - padR) * (t1 - t0) }

    onMeterChanged: cv.requestPaint()
    onWidthChanged: cv.requestPaint()
    onHeightChanged: cv.requestPaint()
    Connections { target: Theme; function onDarkChanged() { cv.requestPaint() } }

    Canvas {
        id: cv
        anchors.fill: parent
        onPaint: {
            const ctx = getContext("2d")
            ctx.reset()
            if (chart.width < 50 || !chart.meter.series) return
            const s = chart.series
            const W = chart.width, H = chart.height
            const top = chart.padT, bot = H - chart.padB
            ctx.font = "11px Inter"
            ctx.lineJoin = "round"
            ctx.lineCap = "round"

            // horizontal grid + labels
            for (let v = 0; v <= chart.yMax; v += 25) {
                const y = Math.round(chart.yOf(v)) + 0.5
                ctx.strokeStyle = C.css(Theme.border, v === 0 ? 1.6 : 0.9)
                ctx.lineWidth = 1
                ctx.beginPath(); ctx.moveTo(chart.padL, y); ctx.lineTo(W - chart.padR, y); ctx.stroke()
                ctx.fillStyle = C.css(Theme.text3)
                ctx.textAlign = "right"
                ctx.fillText(v === 100 ? "100 %" : String(v), chart.padL - 8, y + 4)
            }
            // day gridlines and labels
            const ds = [chart.t0].concat(chart.dayStarts).concat([chart.t1])
            ctx.textAlign = "center"
            for (let i = 0; i < ds.length - 1; i++) {
                const xa = chart.xOf(ds[i]), xb = chart.xOf(ds[i + 1])
                if (i > 0) {
                    ctx.strokeStyle = C.css(Theme.border, 0.9)
                    ctx.beginPath(); ctx.moveTo(Math.round(xa) + 0.5, top - 6); ctx.lineTo(Math.round(xa) + 0.5, bot); ctx.stroke()
                }
                const w = xb - xa
                const mid = (ds[i] + ds[i + 1]) / 2
                const lbl = w > 58 ? Fmt.weekday(mid) + " " + Fmt.dayNum(mid) : (w > 26 ? Fmt.weekday(mid) : "")
                ctx.fillStyle = C.css(Theme.text3)
                ctx.fillText(lbl, (xa + xb) / 2, bot + 18)
            }
            // 100 % line
            ctx.strokeStyle = C.css(Theme.danger, 0.55)
            ctx.lineWidth = 1.2
            ctx.beginPath(); ctx.moveTo(chart.padL, chart.yOf(100)); ctx.lineTo(W - chart.padR, chart.yOf(100)); ctx.stroke()

            function line(pts, col, width, dash, col2) {
                if (!pts || pts.length < 2) return
                ctx.strokeStyle = col
                ctx.lineWidth = width
                ctx.setLineDash(dash || [])
                ctx.beginPath()
                ctx.moveTo(chart.xOf(pts[0][0]), chart.yOf(pts[0][col2 || 1]))
                for (let i = 1; i < pts.length; i++) ctx.lineTo(chart.xOf(pts[i][0]), chart.yOf(pts[i][col2 || 1]))
                ctx.stroke()
                ctx.setLineDash([])
            }
            // typical week, ideal pace
            if (chart.detailed) {
                line(s.typical, C.css(Theme.text3, 0.7), 1.2)
                line(s.ideal, C.css(Theme.text2, 0.85), 1.5, [5, 4])
            }

            // forecast: band (8 chances out of 10) and median, capped at 100 like the meter
            const fan = (s.fan || []).map(q => [q[0], Math.min(q[1], 100), Math.min(q[2], 100), Math.min(q[3], 100)])
            if (fan.length > 1) {
                ctx.fillStyle = C.css(chart.fcColor, Theme.dark ? 0.16 : 0.13)
                ctx.beginPath()
                ctx.moveTo(chart.xOf(fan[0][0]), chart.yOf(fan[0][3]))
                for (let i = 1; i < fan.length; i++) ctx.lineTo(chart.xOf(fan[i][0]), chart.yOf(fan[i][3]))
                for (let i = fan.length - 1; i >= 0; i--) ctx.lineTo(chart.xOf(fan[i][0]), chart.yOf(fan[i][1]))
                ctx.closePath()
                ctx.fill()
                line(fan, C.css(chart.fcColor, 0.95), 2, [6, 4], 2)
                // end label: where the week lands (the moment of reaching 100 % says it otherwise)
                const lastF = fan[fan.length - 1]
                const p50 = chart.fc.p50
                if (p50 !== undefined && !chart.fc.hit_ts_p50) {
                    ctx.font = "600 11px Inter"
                    const txt = "\u2248 " + Fmt.pct(Math.min(p50, 100))
                    ctx.textAlign = "right"
                    ctx.lineWidth = 3.5
                    ctx.strokeStyle = C.css(Theme.surface, 0.9)
                    const ty = Math.max(top + 10, chart.yOf(lastF[2]) - 8)
                    ctx.strokeText(txt, W - chart.padR - 2, ty)
                    ctx.fillStyle = C.css(chart.fcColor)
                    ctx.fillText(txt, W - chart.padR - 2, ty)
                    ctx.font = "11px Inter"
                }
            }

            // observed + soft area
            const resets = chart.meter.resets || []
            for (const a of C.cutAtResets(s.actual, resets, true)) {
                if (a.length < 2) continue
                const grad = ctx.createLinearGradient(0, top, 0, bot)
                grad.addColorStop(0, C.css(chart.lineColor, Theme.dark ? 0.22 : 0.16))
                grad.addColorStop(1, C.css(chart.lineColor, 0))
                ctx.fillStyle = grad
                ctx.beginPath()
                ctx.moveTo(chart.xOf(a[0][0]), bot)
                for (const p of a) ctx.lineTo(chart.xOf(p[0]), chart.yOf(p[1]))
                ctx.lineTo(chart.xOf(a[a.length - 1][0]), bot)
                ctx.closePath()
                ctx.fill()
                line(a, C.css(chart.lineColor), 2.4)
            }

            // "maintenant"
            if (chart.now > chart.t0 && chart.now < chart.t1) {
                const xn = Math.round(chart.xOf(chart.now)) + 0.5
                ctx.strokeStyle = C.css(Theme.text2, 0.55)
                ctx.lineWidth = 1
                ctx.beginPath(); ctx.moveTo(xn, top - 4); ctx.lineTo(xn, bot); ctx.stroke()
                ctx.fillStyle = C.css(Theme.text2)
                ctx.textAlign = xn > W - 60 ? "right" : (xn < chart.padL + 40 ? "left" : "center")
                ctx.fillText(qsTr("maintenant"), xn, 13)
                const used = chart.meter.used_pct_est
                if (used !== undefined) {
                    ctx.fillStyle = C.css(Theme.surface)
                    ctx.beginPath(); ctx.arc(xn, chart.yOf(used), 6, 0, 2 * Math.PI); ctx.fill()
                    ctx.fillStyle = C.css(chart.lineColor)
                    ctx.beginPath(); ctx.arc(xn, chart.yOf(used), 4, 0, 2 * Math.PI); ctx.fill()
                }
            }
            // resets used in the week: the meter restarted there
            for (const r of resets)
                C.resetMark(ctx, chart.xOf(r.ts), chart.yOf(100) + 4, bot, W - chart.padR,
                            [r.kind === "plan_change" ? qsTr("nouvel abonnement") : qsTr("reset utilisé"),
                             Fmt.pct(r.from_pct) + " \u2192 " + Fmt.pct(r.to_pct)],
                            C.css(Theme.opportunity), C.css(Theme.surface, 0.9))
            // moment of reaching 100 %: an alarm when it would block, the goal right before the reset
            const f = chart.fc
            if (f.hit_ts_p50) {
                const hc = chart.blocks ? Theme.danger : Theme.ok
                const xh = chart.xOf(f.hit_ts_p50), yh = chart.yOf(100)
                ctx.fillStyle = C.css(Theme.surface)
                ctx.beginPath(); ctx.arc(xh, yh, 7, 0, 2 * Math.PI); ctx.fill()
                ctx.fillStyle = C.css(hc)
                ctx.beginPath(); ctx.arc(xh, yh, 5, 0, 2 * Math.PI); ctx.fill()
                ctx.font = "600 11px Inter"
                const txt = (chart.blocks ? qsTr("bloqué %1 %2") : qsTr("100\u00a0% %1 %2")).arg(Fmt.weekday(f.hit_ts_p50)).arg(Fmt.time(f.hit_ts_p50))
                const tw = ctx.measureText(txt).width
                ctx.textAlign = "left"
                const tx = Math.min(xh + 10, W - chart.padR - tw)
                ctx.lineJoin = "round"
                ctx.lineWidth = 3.5
                ctx.strokeStyle = C.css(Theme.surface, 0.9)
                ctx.strokeText(txt, tx, yh - 10)
                ctx.fillStyle = C.css(hc)
                ctx.fillText(txt, tx, yh - 10)
            }
        }
    }

    // ---- hover layer
    property real hx: -1
    readonly property real ht: hx >= 0 ? tOf(hx) : 0
    readonly property var hv: {
        if (hx < 0) return null
        const s = series
        const t = ht
        const actual = t <= now ? C.stepAt(s.actual, t, 1) : null
        return {
            actual: actual,
            ideal: C.interp(s.ideal, t, 1),
            typical: C.interp(s.typical, t, 1),
            p10: C.interp(s.fan, t, 1), p50: C.interp(s.fan, t, 2), p90: C.interp(s.fan, t, 3)
        }
    }
    MouseArea {
        id: hover
        anchors.fill: parent
        hoverEnabled: true
        onPositionChanged: (m) => chart.hx = (m.x >= chart.padL && m.x <= chart.width - chart.padR) ? m.x : -1
        onExited: chart.hx = -1
    }
    Rectangle {
        visible: chart.hx >= 0
        x: chart.hx
        y: chart.padT - 4
        width: 1
        height: chart.height - chart.padT - chart.padB + 4
        color: Theme.text2
        opacity: 0.6
    }
    Repeater {
        model: chart.hv ? [
            { v: chart.hv.actual, c: chart.lineColor },
            { v: chart.hv.p50 !== null && chart.hv.p50 !== undefined ? Math.min(chart.hv.p50, 100) : null, c: chart.fcColor },
            { v: chart.detailed ? chart.hv.ideal : null, c: Theme.text2 }
        ] : []
        delegate: Rectangle {
            required property var modelData
            visible: modelData.v !== null && modelData.v !== undefined && modelData.v <= chart.yMax
            width: 9; height: 9; radius: 4.5
            x: chart.hx - 4.5
            y: chart.yOf(modelData.v || 0) - 4.5
            color: modelData.c
            border.width: 2
            border.color: Theme.surface
        }
    }
    Rectangle {
        id: tipBox
        visible: chart.hv !== null
        readonly property real want: chart.hx + 14
        x: want + width > chart.width ? chart.hx - width - 14 : want
        y: chart.padT
        width: tipCol.implicitWidth + 24
        height: tipCol.implicitHeight + 20
        radius: 10
        color: Theme.dark ? "#2A2D37" : "#FFFFFF"
        border.width: 1
        border.color: Theme.borderStrong
        Column {
            id: tipCol
            x: 12; y: 10
            spacing: 4
            Text { text: chart.hv ? Fmt.dateTime(chart.ht) : ""; color: Theme.text; font.pixelSize: Theme.fsSmall; font.weight: Font.DemiBold }
            Repeater {
                model: chart.hv ? [
                    { k: qsTr("Mesuré"), v: chart.hv.actual !== null ? Fmt.pct(chart.hv.actual, 1) : "" , c: chart.lineColor },
                    { k: qsTr("Prévision"), v: chart.hv.p50 !== null ? (chart.hv.p50 >= 100 ? (chart.blocks ? qsTr("%1 (bloqué)") : "%1").arg(Fmt.pct(100)) : "\u2248 " + Fmt.pct(chart.hv.p50)) : "", c: chart.fcColor },
                    { k: qsTr("Probablement"), v: chart.hv.p50 !== null ? qsTr("entre %1 et %2").arg(Fmt.pct(Math.min(chart.hv.p10, 100))).arg(chart.hv.p90 > 100 ? Fmt.pct(100) : Fmt.pct(chart.hv.p90)) : "", c: Theme.alpha(chart.fcColor, 0.4) },
                    { k: qsTr("Rythme idéal"), v: chart.detailed && chart.hv.ideal !== null ? Fmt.pct(chart.hv.ideal) : "", c: Theme.text2 },
                    { k: qsTr("Semaine type"), v: chart.detailed && chart.hv.typical !== null ? Fmt.pct(chart.hv.typical) : "", c: Theme.text3 }
                ].filter(r => r.v.length > 0) : []
                delegate: Row {
                    required property var modelData
                    spacing: 8
                    Rectangle { width: 8; height: 8; radius: 2; color: parent.modelData.c; anchors.verticalCenter: parent.verticalCenter }
                    Text { text: parent.modelData.k; color: Theme.text2; font.pixelSize: Theme.fsSmall; width: 86 }
                    Text { text: parent.modelData.v; color: Theme.text; font.pixelSize: Theme.fsSmall; font.weight: Font.Medium }
                }
            }
        }
    }
}
