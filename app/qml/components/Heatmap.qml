pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import Cadence

// Weekday x hour grid of mean points (sequential, one hue).
// Plain Item with absolute positions: the cell size follows the width without feeding back into
// the implicit width (a Row-based version made the parent layout loop forever).
Item {
    id: hm
    property var cells: []    // 7 x 24
    property real maxValue: 1
    Layout.fillWidth: true
    implicitWidth: 300
    readonly property real labelW: 34
    readonly property real gapPx: 2
    readonly property real cellW: Math.max(6, (width - labelW - 23 * gapPx) / 24)
    readonly property real cellH: Math.min(22, Math.max(12, cellW * 0.8))
    readonly property real gridH: 7 * cellH + 6 * gapPx
    implicitHeight: gridH + 6 + 14

    // Hovered cell, -1 when none.
    property int hoverDay: -1
    property int hoverHour: -1

    Repeater {
        model: 7
        delegate: Text {
            id: dayLabel
            required property int index
            x: 0
            y: dayLabel.index * (hm.cellH + hm.gapPx) + (hm.cellH - dayLabel.height) / 2
            width: hm.labelW
            text: Fmt.weekdayShort(dayLabel.index)
            color: Theme.text3
            font.pixelSize: Theme.fsMicro
        }
    }
    Repeater {
        model: 7 * 24
        delegate: Rectangle {
            id: cell
            required property int index
            readonly property int day: Math.floor(cell.index / 24)
            readonly property int hour: cell.index % 24
            readonly property real v: (hm.cells[cell.day] || [])[cell.hour] || 0
            readonly property real f: hm.maxValue > 0 ? Math.min(1, cell.v / hm.maxValue) : 0
            x: hm.labelW + cell.hour * (hm.cellW + hm.gapPx)
            y: cell.day * (hm.cellH + hm.gapPx)
            width: hm.cellW
            height: hm.cellH
            radius: 3
            color: cell.f <= 0.02 ? Theme.surface2 : Theme.mix(Theme.surface2, Theme.accent, 0.12 + 0.88 * Math.pow(cell.f, 0.8))
            border.width: hm.hoverDay === cell.day && hm.hoverHour === cell.hour ? 1 : 0
            border.color: Theme.text
        }
    }
    Repeater {
        model: 4
        delegate: Text {
            id: hourLabel
            required property int index
            x: hm.labelW + hourLabel.index * 6 * (hm.cellW + hm.gapPx)
            y: hm.gridH + 6
            text: qsTr("%1 h").arg(hourLabel.index * 6)
            color: Theme.text3
            font.pixelSize: Theme.fsMicro
        }
    }

    HoverHandler {
        id: hh
        onPointChanged: {
            const p = hh.point.position
            const d = Math.floor(p.y / (hm.cellH + hm.gapPx))
            const h = Math.floor((p.x - hm.labelW) / (hm.cellW + hm.gapPx))
            const inside = p.x >= hm.labelW && d >= 0 && d < 7 && h >= 0 && h < 24
            hm.hoverDay = inside ? d : -1
            hm.hoverHour = inside ? h : -1
        }
        onHoveredChanged: if (!hh.hovered) { hm.hoverDay = -1; hm.hoverHour = -1 }
    }
    Item {
        id: anchorCell
        x: hm.labelW + Math.max(0, hm.hoverHour) * (hm.cellW + hm.gapPx)
        y: Math.max(0, hm.hoverDay) * (hm.cellH + hm.gapPx)
        width: hm.cellW
        height: hm.cellH
        Tip {
            visible: hm.hoverDay >= 0
            text: hm.hoverDay < 0 ? "" : qsTr("%1, %2 h – %3 h : %4 en moyenne").arg(Fmt.weekdayName(hm.hoverDay))
                  .arg(hm.hoverHour).arg(hm.hoverHour + 1).arg(Fmt.pts((hm.cells[hm.hoverDay] || [])[hm.hoverHour] || 0))
        }
    }
}
