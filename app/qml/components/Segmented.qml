pragma ComponentBehavior: Bound
import QtQuick
import Cadence

// Segmented control: model = [{value, label}], `current` = selected value.
Rectangle {
    id: seg
    property var model: []
    property var current
    property bool compact: false
    signal picked(var value)

    implicitHeight: compact ? 30 : 34
    implicitWidth: row.implicitWidth + 6
    radius: 10
    color: Theme.surface2
    border.width: 1
    border.color: Theme.border

    Row {
        id: row
        anchors.centerIn: parent
        spacing: 2
        Repeater {
            model: seg.model
            delegate: Rectangle {
                required property var modelData
                readonly property bool sel: modelData.value === seg.current
                height: seg.height - 6
                width: lbl.implicitWidth + (seg.compact ? 18 : 24)
                radius: 8
                color: sel ? (Theme.dark ? Theme.surface3 : Theme.surface) : (ma.containsMouse ? Theme.alpha(Theme.surface3, 0.5) : "transparent")
                border.width: sel && !Theme.dark ? 1 : 0
                border.color: Theme.border
                Text {
                    id: lbl
                    anchors.centerIn: parent
                    text: parent.modelData.label
                    color: parent.sel ? Theme.text : Theme.text2
                    font.pixelSize: seg.compact ? Theme.fsSmall : Theme.fsBody
                    font.weight: parent.sel ? Font.DemiBold : Font.Normal
                }
                MouseArea {
                    id: ma
                    anchors.fill: parent
                    hoverEnabled: true
                    cursorShape: Qt.PointingHandCursor
                    onClicked: { seg.current = parent.modelData.value; seg.picked(parent.modelData.value) }
                }
            }
        }
    }
}
