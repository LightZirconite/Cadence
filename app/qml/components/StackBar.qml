pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import Cadence

// One horizontal bar split into segments with 2 px surface gaps. segments: [{label, value, color, display}]
ColumnLayout {
    id: sb
    property var segments: []
    property bool showLegend: true
    property int barHeight: 12
    spacing: 12
    Layout.fillWidth: true
    readonly property real total: {
        let t = 0
        for (const s of segments) t += Math.max(0, s.value || 0)
        return t
    }
    Item {
        id: bar
        Layout.fillWidth: true
        implicitHeight: sb.barHeight
        Rectangle { anchors.fill: parent; radius: height / 2; color: Theme.surface2; visible: sb.total <= 0 }
        Row {
            anchors.fill: parent
            spacing: 2
            Repeater {
                model: sb.total > 0 ? sb.segments : []
                delegate: Rectangle {
                    required property var modelData
                    required property int index
                    readonly property int n: sb.segments.length
                    width: Math.max(0, (bar.width - 2 * (n - 1)) * Math.max(0, modelData.value || 0) / sb.total)
                    visible: width > 0.5
                    height: bar.height
                    radius: 3
                    color: modelData.color
                    HoverHandler { id: h }
                    Tip { visible: h.hovered; text: parent.modelData.label + " : " + (parent.modelData.display || Fmt.num(parent.modelData.value, 1)) }
                }
            }
        }
    }
    Flow {
        visible: sb.showLegend
        Layout.fillWidth: true
        spacing: 16
        Repeater {
            model: sb.segments
            delegate: Row {
                required property var modelData
                spacing: 6
                Rectangle { width: 10; height: 10; radius: 3; color: parent.modelData.color; anchors.verticalCenter: parent.verticalCenter }
                Text {
                    text: parent.modelData.label
                    color: Theme.text2
                    font.pixelSize: Theme.fsSmall
                    anchors.verticalCenter: parent.verticalCenter
                }
                Text {
                    text: parent.modelData.display || ""
                    color: Theme.text
                    font.pixelSize: Theme.fsSmall
                    font.weight: Font.DemiBold
                    anchors.verticalCenter: parent.verticalCenter
                }
            }
        }
    }
}
