pragma ComponentBehavior: Bound
import QtQuick
import Cadence
import "charts.js" as C

// Current window, two panels on one time axis (no dual y-axis):
// top = meter level (observed + ideal), bottom = points per hour stacked by family + non-local.
Item {
    id: chart
    property var meter: ({})
    property var points: []          // timeline points: {ts, pts, non_local_pts, by_family}
    implicitHeight: 340

    readonly property real t0: meter.window_start || 0
    readonly property real t1: meter.window_end || 1
    readonly property real padL: 48
    readonly property real padR: 14
    readonly property real topH: (height - 30) * 0.42
    readonly property real gapH: 26
    readonly property real barTop: topH + gapH
    readonly property real barBot: height - 26
    readonly property var fams: ["fable", "opus", "sonnet", "haiku", "other"]
    readonly property real barMax: {
        let m = 0
        for (const p of points) m = Math.max(m, (p.pts || 0) + (p.non_local_pts || 0))
        return C.niceMax(m, 1)
    }
    function xOf(t) { return padL + (t - t0) / Math.max(1, t1 - t0) * (width - padL - padR) }
    function tOf(x) { return t0 + (x - padL) / Math.max(1, width - padL - padR) * (t1 - t0) }

    onPointsChanged: cv.requestPaint()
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
            if (chart.width < 50) return
            const W = chart.width
            ctx.font = "11px Inter"
            const yTop = (v) => 24 + (1 - v / 100) * (chart.topH - 24)
            const yBar = (v) => chart.barBot - v / chart.barMax * (chart.barBot - chart.barTop)

            // grids
            ctx.lineWidth = 1
            ctx.textAlign = "right"
            for (const v of [0, 50, 100]) {
                const y = Math.round(yTop(v)) + 0.5
                ctx.strokeStyle = C.css(v === 100 ? Theme.danger : Theme.border, v === 100 ? 0.5 : 1)
                ctx.beginPath(); ctx.moveTo(chart.padL, y); ctx.lineTo(W - chart.padR, y); ctx.stroke()
                ctx.fillStyle = C.css(Theme.text3)
                ctx.fillText(v === 100 ? Fmt.pct(100) : String(v), chart.padL - 8, y + 4)
            }
            for (const v of [0, chart.barMax / 2, chart.barMax]) {
                const y = Math.round(yBar(v)) + 0.5
                ctx.strokeStyle = C.css(Theme.border, 1)
                ctx.beginPath(); ctx.moveTo(chart.padL, y); ctx.lineTo(W - chart.padR, y); ctx.stroke()
                ctx.fillStyle = C.css(Theme.text3)
                ctx.fillText(Fmt.num(v, v < 10 && v % 1 ? 1 : 0), chart.padL - 8, y + 4)
            }
            ctx.textAlign = "left"
            ctx.fillStyle = C.css(Theme.text3)
            ctx.fillText(qsTr("Niveau du compteur"), chart.padL, 11)
            ctx.fillText(qsTr("Points par heure"), chart.padL, chart.barTop - 8)

            // days
            const ds = [chart.t0].concat(Fmt.dayStarts(chart.t0, chart.t1)).concat([chart.t1])
            ctx.textAlign = "center"
            for (let i = 0; i < ds.length - 1; i++) {
                const xa = chart.xOf(ds[i]), xb = chart.xOf(ds[i + 1])
                if (i > 0) {
                    ctx.strokeStyle = C.css(Theme.border, 0.9)
                    ctx.beginPath(); ctx.moveTo(Math.round(xa) + 0.5, 4); ctx.lineTo(Math.round(xa) + 0.5, chart.barBot); ctx.stroke()
                }
                const mid = (ds[i] + ds[i + 1]) / 2
                const w = xb - xa
                ctx.fillStyle = C.css(Theme.text3)
                ctx.fillText(w > 58 ? Fmt.weekday(mid) + " " + Fmt.dayNum(mid) : (w > 26 ? Fmt.weekday(mid) : ""), (xa + xb) / 2, chart.barBot + 18)
            }

            // bars
            const bw = Math.max(1, (W - chart.padL - chart.padR) / 168 - 1)
            for (const p of chart.points) {
                const x = chart.xOf(p.ts) + 0.5
                let acc = 0
                const segs = chart.fams.map(f => ({ v: (p.by_family || {})[f] || 0, c: Theme.family(f) }))
                segs.push({ v: p.non_local_pts || 0, c: Theme.nonLocal })
                for (const sg of segs) {
                    if (sg.v <= 0) continue
                    const y0 = yBar(acc), y1 = yBar(acc + sg.v)
                    ctx.fillStyle = C.css(sg.c)
                    ctx.fillRect(x, y1, bw, Math.max(0.6, y0 - y1))
                    acc += sg.v
                }
            }

            // level lines
            const s = chart.meter.series || {}
            function line(pts, col, width, dash) {
                if (!pts || pts.length < 2) return
                ctx.strokeStyle = col; ctx.lineWidth = width; ctx.setLineDash(dash || [])
                ctx.beginPath()
                ctx.moveTo(chart.xOf(pts[0][0]), yTop(pts[0][1]))
                for (let i = 1; i < pts.length; i++) ctx.lineTo(chart.xOf(pts[i][0]), yTop(Math.min(100, pts[i][1])))
                ctx.stroke(); ctx.setLineDash([])
            }
            const resets = chart.meter.resets || []
            for (const q of C.cutAtResets(s.ideal, resets, false)) line(q, C.css(Theme.text2, 0.8), 1.4, [5, 4])
            for (const q of C.cutAtResets(s.actual, resets, true)) line(q, C.css(Theme.accent), 2.2)
            for (const r of resets)
                C.resetMark(ctx, chart.xOf(r.ts), yTop(100) + 4, chart.barBot, W - chart.padR,
                            [r.kind === "plan_change" ? qsTr("nouvel abonnement") : qsTr("reset utilisé")],
                            C.css(Theme.opportunity), C.css(Theme.surface, 0.9))
        }
    }

    // hover: one hour
    property int hi: -1
    MouseArea {
        anchors.fill: parent
        hoverEnabled: true
        onPositionChanged: (m) => {
            if (m.x < chart.padL || m.x > chart.width - chart.padR) { chart.hi = -1; return }
            const t = chart.tOf(m.x)
            let best = -1
            for (let i = 0; i < chart.points.length; i++)
                if (chart.points[i].ts <= t && t < chart.points[i].ts + 3600) { best = i; break }
            chart.hi = best
        }
        onExited: chart.hi = -1
    }
    readonly property var hp: hi >= 0 ? points[hi] : null
    Rectangle {
        visible: chart.hp !== null
        x: chart.hp ? chart.xOf(chart.hp.ts) - 1 : 0
        y: chart.barTop
        width: Math.max(3, (chart.width - chart.padL - chart.padR) / 168 + 2)
        height: chart.barBot - chart.barTop
        color: Theme.alpha(Theme.text, 0.08)
    }
    Rectangle {
        visible: chart.hp !== null
        readonly property real px: chart.hp ? chart.xOf(chart.hp.ts) : 0
        x: px + 16 + width > chart.width ? px - width - 12 : px + 16
        y: chart.barTop - 10
        width: col.implicitWidth + 24
        height: col.implicitHeight + 20
        radius: 10
        color: Theme.dark ? "#2A2D37" : "#FFFFFF"
        border.width: 1
        border.color: Theme.borderStrong
        Column {
            id: col
            x: 12; y: 10
            spacing: 4
            Text {
                text: chart.hp ? Fmt.day(chart.hp.ts) + ", " + Fmt.time(chart.hp.ts) + "–" + Fmt.time(chart.hp.ts + 3600) : ""
                color: Theme.text; font.pixelSize: Theme.fsSmall; font.weight: Font.DemiBold
            }
            Repeater {
                model: {
                    if (!chart.hp) return []
                    const rows = []
                    for (const f of chart.fams) {
                        const v = (chart.hp.by_family || {})[f] || 0
                        if (v > 0.005) rows.push({ k: Fmt.family(f), v: v, c: Theme.family(f) })
                    }
                    if ((chart.hp.non_local_pts || 0) > 0.005) rows.push({ k: qsTr("Hors de cette machine"), v: chart.hp.non_local_pts, c: Theme.nonLocal })
                    rows.push({ k: qsTr("Total"), v: (chart.hp.pts || 0) + (chart.hp.non_local_pts || 0), c: "transparent" })
                    return rows
                }
                delegate: Row {
                    required property var modelData
                    spacing: 8
                    Rectangle { width: 8; height: 8; radius: 2; color: parent.modelData.c; anchors.verticalCenter: parent.verticalCenter }
                    Text { text: parent.modelData.k; color: Theme.text2; font.pixelSize: Theme.fsSmall; width: 140 }
                    Text { text: Fmt.pts(parent.modelData.v); color: Theme.text; font.pixelSize: Theme.fsSmall; font.weight: Font.Medium }
                }
            }
        }
    }
}
