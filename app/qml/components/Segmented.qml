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

    implicitHeight: compact ? 30 : 38
    implicitWidth: row.implicitWidth + 8
    radius: compact ? 10 : 13
    color: Theme.dark ? Theme.surface : Theme.surface3
    border.width: Theme.dark ? 1 : 0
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
                height: seg.height - 8
                width: lbl.implicitWidth + (seg.compact ? 18 : 28)
                radius: seg.compact ? 7 : 10
                color: sel ? (Theme.dark ? Theme.surface3 : Theme.surface) : (ma.containsMouse ? Theme.alpha(Theme.dark ? Theme.surface3 : Theme.surface, 0.5) : "transparent")
                border.width: 0
                Behavior on color { ColorAnimation { duration: Theme.durFast } }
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
