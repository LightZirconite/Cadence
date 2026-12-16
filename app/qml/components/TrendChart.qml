pragma ComponentBehavior: Bound
import QtQuick
import Cadence
import "charts.js" as C

// Weekly demand of the past windows against the 100 % line (oldest left, current right).
Item {
    id: chart
    property var windows: []          // WindowSummary, newest first
    property var currentForecast: null // p50 of the current window
    property int selected: -1          // index in `windows`
    signal picked(int index)
    implicitHeight: 220

    readonly property var items: windows.slice().reverse()
    readonly property real padL: 48
    readonly property real padR: 8
    readonly property real padT: 14
    readonly property real padB: 28
    readonly property real yMax: {
        let m = 100
        for (const w of windows) m = Math.max(m, w.final_pct || 0)
        if (currentForecast) m = Math.max(m, currentForecast)
        return Math.ceil((m + 5) / 20) * 20
    }
    readonly property real slot: (width - padL - padR) / Math.max(1, items.length)
    function yOf(v) { return padT + (1 - v / yMax) * (height - padT - padB) }

    onWindowsChanged: cv.requestPaint()
    onSelectedChanged: cv.requestPaint()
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
            const W = chart.width, bot = chart.height - chart.padB
            ctx.font = "11px Inter"
            ctx.textAlign = "right"
            for (let v = 0; v <= chart.yMax; v += 50) {
                const y = Math.round(chart.yOf(v)) + 0.5
                ctx.strokeStyle = C.css(Theme.border)
                ctx.lineWidth = 1
                ctx.beginPath(); ctx.moveTo(chart.padL, y); ctx.lineTo(W - chart.padR, y); ctx.stroke()
                ctx.fillStyle = C.css(Theme.text3)
                ctx.fillText(v === 100 ? Fmt.pct(100) : String(v), chart.padL - 8, y + 4)
            }
            const n = chart.items.length
            const bw = Math.min(34, chart.slot * 0.62)
            for (let i = 0; i < n; i++) {
                const w = chart.items[i]
                const idx = n - 1 - i
                const cx = chart.padL + chart.slot * (i + 0.5)
                const v = w.final_pct || 0
                let col = w.capped ? Theme.warn : Theme.accent
                if (!w.complete) col = Theme.accent
                let a = w.estimated ? 0.45 : 0.9
                if (chart.selected >= 0 && chart.selected !== idx) a *= 0.55
                if (!w.complete && chart.currentForecast) {
                    // projected part, hollow
                    const yp = chart.yOf(chart.currentForecast)
                    ctx.strokeStyle = C.css(Theme.accent, 0.8)
                    ctx.setLineDash([3, 3])
                    ctx.lineWidth = 1.4
                    ctx.strokeRect(cx - bw / 2 + 0.7, yp, bw - 1.4, chart.yOf(v) - yp)
                    ctx.setLineDash([])
                }
                // organic demand solid, deliberate fill-up on top (lighter, hatched)
                const fill = Math.min(v, w.fillup_pts || 0)
                const yo = chart.yOf(v - fill)
                ctx.fillStyle = C.css(col, a)
                C.roundRectTop(ctx, cx - bw / 2, yo, bw, bot - yo, fill > 0 ? 1 : 4)
                ctx.fill()
                if (fill > 0) {
                    const yt = chart.yOf(v)
                    ctx.save()
                    C.roundRectTop(ctx, cx - bw / 2, yt, bw, yo - yt, 4)
                    ctx.fillStyle = C.css(Theme.opportunity, 0.22 * a / 0.9)
                    ctx.fill()
                    ctx.clip()
                    ctx.strokeStyle = C.css(Theme.opportunity, 0.75 * a / 0.9)
                    ctx.lineWidth = 1.4
                    for (let k = -bw; k < yo - yt + bw; k += 5) {
                        ctx.beginPath(); ctx.moveTo(cx - bw / 2, yt + k + bw); ctx.lineTo(cx + bw / 2, yt + k); ctx.stroke()
                    }
                    ctx.restore()
                }
                if (w.extra_resets > 0) {
                    ctx.fillStyle = C.css(Theme.opportunity)
                    ctx.beginPath(); ctx.arc(cx, chart.yOf(v) - 7, 3, 0, 2 * Math.PI); ctx.fill()
                }
                ctx.fillStyle = C.css(chart.selected === idx ? Theme.text : Theme.text3)
                ctx.textAlign = "center"
                if (chart.slot > 34 || i % 2 === (n - 1) % 2)
                    ctx.fillText(qsTr("%1/%2").arg(Fmt.dayNum(w.start)).arg(new Date(w.start * 1000).getMonth() + 1), cx, bot + 18)
            }
            ctx.strokeStyle = C.css(Theme.danger, 0.6)
            ctx.lineWidth = 1.2
            ctx.beginPath(); ctx.moveTo(chart.padL, chart.yOf(100)); ctx.lineTo(W - chart.padR, chart.yOf(100)); ctx.stroke()
        }
    }
    property int hover: -1
    MouseArea {
        anchors.fill: parent
        hoverEnabled: true
        cursorShape: chart.hover >= 0 ? Qt.PointingHandCursor : Qt.ArrowCursor
        onPositionChanged: (m) => {
            const i = Math.floor((m.x - chart.padL) / chart.slot)
            chart.hover = (i >= 0 && i < chart.items.length) ? chart.items.length - 1 - i : -1
        }
        onExited: chart.hover = -1
        onClicked: if (chart.hover >= 0) chart.picked(chart.hover)
    }
    Rectangle {
        visible: chart.hover >= 0
        readonly property var w: chart.hover >= 0 ? chart.windows[chart.hover] : null
        readonly property real cx: chart.padL + chart.slot * (chart.items.length - 1 - chart.hover + 0.5)
        x: cx + 14 + width > chart.width ? cx - width - 14 : cx + 14
        y: chart.padT
        width: tc.implicitWidth + 24
        height: tc.implicitHeight + 20
        radius: 10
        color: Theme.dark ? "#2A2D37" : "#FFFFFF"
        border.width: 1
        border.color: Theme.borderStrong
        Column {
            id: tc
            x: 12; y: 10
            spacing: 3
            Text { text: parent.parent.w ? Fmt.range(parent.parent.w.start, parent.parent.w.end) : ""; color: Theme.text; font.pixelSize: Theme.fsSmall; font.weight: Font.DemiBold }
            Text {
                text: {
                    const w = parent.parent.w
                    if (!w) return ""
                    const fill = Math.min(w.final_pct, w.fillup_pts || 0)
                    return (w.complete ? qsTr("Demande %1") : qsTr("En cours %1")).arg(Fmt.pct(w.final_pct - fill))
                         + (fill >= 1 ? qsTr(" + %1 brûlés avant le reset").arg(Fmt.pct(fill)) : "")
                         + (w.capped ? qsTr(" · plafonnée") : "")
                }
                color: Theme.text2; font.pixelSize: Theme.fsSmall
            }
            Text {
                visible: !!(parent.parent.w && !parent.parent.w.complete && chart.currentForecast)
                text: qsTr("Prévision %1").arg(Fmt.pct(chart.currentForecast))
                color: Theme.text2; font.pixelSize: Theme.fsSmall
            }
        }
    }
}
