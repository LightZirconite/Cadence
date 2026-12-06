import QtQuick
import Cadence
import "charts.js" as C

// Cumulative curve of one window (values every 6 h) with a faint 100 % line.
Canvas {
    id: sp
    property var values: []
    property real maxValue: 100
    property color color: Theme.accent
    property int slots: 29
    implicitHeight: 44
    onValuesChanged: requestPaint()
    onWidthChanged: requestPaint()
    onColorChanged: requestPaint()
    onPaint: {
        const ctx = getContext("2d")
        ctx.reset()
        const W = width, H = height
        const top = Math.max(sp.maxValue, 100)
        const X = (i) => 2 + i / (sp.slots - 1) * (W - 4)
        const Y = (v) => 3 + (1 - Math.min(v, top) / top) * (H - 6)
        ctx.strokeStyle = C.css(Theme.danger, 0.35)
        ctx.lineWidth = 1
        ctx.setLineDash([3, 3])
        ctx.beginPath(); ctx.moveTo(0, Math.round(Y(100)) + 0.5); ctx.lineTo(W, Math.round(Y(100)) + 0.5); ctx.stroke()
        ctx.setLineDash([])
        const v = sp.values || []
        if (v.length < 2) return
        const grad = ctx.createLinearGradient(0, 0, 0, H)
        grad.addColorStop(0, C.css(sp.color, 0.25))
        grad.addColorStop(1, C.css(sp.color, 0))
        ctx.fillStyle = grad
        ctx.beginPath()
        ctx.moveTo(X(0), H)
        for (let i = 0; i < v.length; i++) ctx.lineTo(X(i), Y(v[i]))
        ctx.lineTo(X(v.length - 1), H)
        ctx.closePath()
        ctx.fill()
        ctx.strokeStyle = C.css(sp.color)
        ctx.lineWidth = 1.8
        ctx.lineJoin = "round"
        ctx.beginPath()
        for (let i = 0; i < v.length; i++) i === 0 ? ctx.moveTo(X(i), Y(v[i])) : ctx.lineTo(X(i), Y(v[i]))
        ctx.stroke()
    }
}
