import QtQuick
import QtQuick.Layouts
import Cadence

// KPI tile: quiet label, big value, one or two small lines, optional progress bar.
Card {
    id: tile
    property string label: ""
    property string icon: ""
    property string value: ""
    property string unit: ""
    property string line1: ""
    property string line2: ""
    property string help: ""
    property color valueColor: Theme.text
    property var progress: null      // 0..1, or null
    property color progressColor: Theme.accent
    property bool loading: false
    padding: 18
    spacing: 8
    Layout.fillWidth: true
    Layout.preferredWidth: 100
    // Tiles sharing a row share its height (content stays packed at the top).
    Layout.fillHeight: true

    RowLayout {
        Layout.fillWidth: true
        spacing: 7
        Icon { visible: tile.icon.length > 0; name: tile.icon; size: 16; color: Theme.text3 }
        Text {
            text: tile.label
            color: Theme.text2
            font.pixelSize: Theme.fsSmall
            font.weight: Font.Medium
            elide: Text.ElideRight
            Layout.fillWidth: true
        }
        InfoDot { text: tile.help }
    }
    Skeleton { visible: tile.loading; implicitHeight: 30; Layout.preferredWidth: 120; Layout.fillWidth: false }
    Row {
        visible: !tile.loading
        spacing: 5
        Text {
            text: tile.value
            color: tile.valueColor
            font.pixelSize: Theme.fsHero
            font.weight: Font.DemiBold
            font.letterSpacing: -0.6
        }
        Text {
            visible: tile.unit.length > 0
            text: tile.unit
            color: Theme.text2
            font.pixelSize: Theme.fsBody
            anchors.baseline: parent.children[0].baseline
        }
    }
    Rectangle {
        visible: tile.progress !== null && !tile.loading
        Layout.fillWidth: true
        height: 6; radius: 3
        color: Theme.surface2
        Rectangle {
            height: parent.height; radius: 3
            width: Math.max(tile.progress > 0 ? 6 : 0, parent.width * Math.min(1, Math.max(0, tile.progress || 0)))
            color: tile.progressColor
            Behavior on width { NumberAnimation { duration: Theme.dur; easing.type: Easing.OutCubic } }
        }
    }
    Text {
        visible: tile.line1.length > 0 && !tile.loading
        text: tile.line1
        color: Theme.text2
        font.pixelSize: Theme.fsSmall
        wrapMode: Text.WordWrap
        Layout.fillWidth: true
    }
    Text {
        visible: tile.line2.length > 0 && !tile.loading
        text: tile.line2
        color: Theme.text3
        font.pixelSize: Theme.fsSmall
        wrapMode: Text.WordWrap
        Layout.fillWidth: true
    }
}
