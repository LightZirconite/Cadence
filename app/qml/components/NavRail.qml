pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import Cadence

// Left navigation: labels from 900 px, icons only below.
Rectangle {
    id: rail
    property var pages: []
    property string current: ""
    property bool labels: true
    signal picked(string id)
    signal refresh()

    width: labels ? 216 : 72
    color: Theme.rail
    Rectangle { anchors.right: parent.right; width: 1; height: parent.height; color: Theme.border }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: rail.labels ? 14 : 12
        anchors.topMargin: 18
        spacing: 4

        // brand
        RowLayout {
            Layout.fillWidth: true
            Layout.bottomMargin: 18
            Layout.leftMargin: rail.labels ? 8 : 0
            spacing: 10
            Item {
                implicitWidth: 28; implicitHeight: 28
                Layout.alignment: rail.labels ? Qt.AlignLeft : Qt.AlignHCenter
                Layout.fillWidth: !rail.labels
                Gauge {
                    anchors.centerIn: parent
                    width: 30; height: 30
                    thickness: 4
                    value: 72
                    toneColor: Theme.accent
                    centerText: ""
                    p10: null; p50: null; p90: null
                }
            }
            Text {
                visible: rail.labels
                text: "Cadence"
                color: Theme.text
                font.pixelSize: 17
                font.weight: Font.DemiBold
                font.letterSpacing: -0.2
                Layout.fillWidth: true
            }
        }

        Repeater {
            model: rail.pages
            delegate: Rectangle {
                id: item
                required property var modelData
                required property int index
                readonly property bool sel: rail.current === modelData.id
                Layout.fillWidth: true
                implicitHeight: 40
                radius: 10
                color: sel ? Theme.accentSoft : (ma.containsMouse ? Theme.alpha(Theme.surface3, 0.55) : "transparent")
                Rectangle {
                    visible: item.sel
                    width: 3; height: 18; radius: 1.5
                    anchors.verticalCenter: parent.verticalCenter
                    x: 0
                    color: Theme.accent
                }
                RowLayout {
                    anchors.fill: parent
                    anchors.leftMargin: rail.labels ? 12 : 0
                    spacing: 12
                    Icon {
                        name: item.modelData.icon
                        size: 20
                        color: item.sel ? Theme.accent : Theme.text2
                        Layout.alignment: rail.labels ? Qt.AlignVCenter : Qt.AlignCenter
                        Layout.fillWidth: !rail.labels
                    }
                    Text {
                        visible: rail.labels
                        text: item.modelData.label
                        color: item.sel ? Theme.text : Theme.text2
                        font.pixelSize: Theme.fsBody + 1
                        font.weight: item.sel ? Font.DemiBold : Font.Normal
                        Layout.fillWidth: true
                    }
                    Text {
                        visible: rail.labels && ma.containsMouse
                        text: "Ctrl+" + (item.index + 1)
                        color: Theme.text3
                        font.pixelSize: Theme.fsMicro
                        Layout.rightMargin: 10
                    }
                }
                MouseArea {
                    id: ma
                    anchors.fill: parent
                    hoverEnabled: true
                    cursorShape: Qt.PointingHandCursor
                    onClicked: rail.picked(item.modelData.id)
                }
                Tip { visible: !rail.labels && ma.containsMouse; text: item.modelData.label + "  (Ctrl+" + (item.index + 1) + ")" }
            }
        }

        Item { Layout.fillHeight: true }

        // freshness + refresh
        Rectangle {
            Layout.fillWidth: true
            implicitHeight: rail.labels ? statusCol.implicitHeight + 20 : 44
            radius: 12
            color: rail.labels ? Theme.surface : "transparent"
            border.width: rail.labels ? 1 : 0
            border.color: Theme.border
            RowLayout {
                id: statusCol
                anchors.fill: parent
                anchors.margins: rail.labels ? 10 : 0
                anchors.leftMargin: rail.labels ? 12 : 0
                spacing: 10
                FreshDot { Layout.alignment: rail.labels ? Qt.AlignVCenter : Qt.AlignCenter; Layout.fillWidth: !rail.labels; visible: rail.labels }
                ColumnLayout {
                    visible: rail.labels
                    spacing: 1
                    Layout.fillWidth: true
                    Text {
                        text: FreshState.label
                        color: Theme.text
                        font.pixelSize: Theme.fsSmall
                        font.weight: Font.Medium
                        elide: Text.ElideRight
                        Layout.fillWidth: true
                    }
                    Text {
                        text: FreshState.detail
                        color: Theme.text3
                        font.pixelSize: Theme.fsMicro
                        elide: Text.ElideRight
                        Layout.fillWidth: true
                    }
                }
                Button {
                    icon: "refresh"
                    kind: "ghost"
                    compact: true
                    tip: qsTr("Rafraîchir (Ctrl+R)")
                    Layout.alignment: Qt.AlignCenter
                    onClicked: rail.refresh()
                }
            }
        }
    }
}
