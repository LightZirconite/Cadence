pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import Cadence

// Ranked horizontal bars. rows: [{label, sub, value, display, color, family}]
ColumnLayout {
    id: bl
    property var rows: []
    property int max: 8
    property string emptyText: qsTr("Rien à afficher sur cette période.")
    property color barColor: Theme.accent
    spacing: 10
    Layout.fillWidth: true

    readonly property real topValue: {
        let m = 0
        for (const r of rows) m = Math.max(m, r.value || 0)
        return m > 0 ? m : 1
    }

    EmptyState {
        visible: bl.rows.length === 0
        icon: "stats"
        text: bl.emptyText
    }

    Repeater {
        model: bl.rows.slice(0, bl.max)
        delegate: ColumnLayout {
            id: it
            required property var modelData
            required property int index
            spacing: 5
            Layout.fillWidth: true
            RowLayout {
                Layout.fillWidth: true
                spacing: 8
                FamilyDot {
                    visible: !!it.modelData.family
                    family: it.modelData.family || "other"
                }
                Text {
                    text: it.modelData.label
                    color: Theme.text
                    font.pixelSize: Theme.fsBody
                    elide: Text.ElideRight
                    Layout.fillWidth: true
                }
                Text {
                    visible: !!it.modelData.sub
                    text: it.modelData.sub || ""
                    color: Theme.text3
                    font.pixelSize: Theme.fsSmall
                }
                Text {
                    text: it.modelData.display
                    color: Theme.text
                    font.pixelSize: Theme.fsBody
                    font.weight: Font.DemiBold
                    horizontalAlignment: Text.AlignRight
                    Layout.minimumWidth: 52
                }
            }
            Rectangle {
                Layout.fillWidth: true
                height: 6
                radius: 3
                color: Theme.surface2
                Rectangle {
                    height: parent.height
                    radius: 3
                    width: Math.max(4, parent.width * (it.modelData.value || 0) / bl.topValue)
                    color: it.modelData.color || (it.modelData.family ? Theme.family(it.modelData.family) : bl.barColor)
                    Behavior on width { NumberAnimation { duration: Theme.dur; easing.type: Easing.OutCubic } }
                }
            }
        }
    }
}
