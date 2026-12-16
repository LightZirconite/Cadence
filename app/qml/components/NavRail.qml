pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import QtQuick.Shapes
import Cadence

// Left navigation: labels from 900 px, icons only below.
Rectangle {
    id: rail
    property var pages: []
    property string current: ""
    property bool labels: true
    signal picked(string id)
    signal refresh()

    width: labels ? 228 : 76
    color: Theme.rail
    Rectangle { anchors.right: parent.right; width: 1; height: parent.height; color: Theme.border }

    ColumnLayout {
        anchors.fill: parent
        anchors.margins: rail.labels ? 16 : 14
        anchors.topMargin: 20
        anchors.bottomMargin: 16
        spacing: 4

        // brand: a small gauge on a gradient tile, then the name
        RowLayout {
            Layout.fillWidth: true
            Layout.bottomMargin: 22
            Layout.leftMargin: rail.labels ? 6 : 0
            spacing: 11
            Rectangle {
                implicitWidth: 34; implicitHeight: 34
                radius: 11
                Layout.alignment: rail.labels ? Qt.AlignLeft : Qt.AlignHCenter
                gradient: Gradient {
                    orientation: Gradient.Horizontal
                    GradientStop { position: 0; color: Theme.accentFill }
                    GradientStop { position: 1; color: Theme.accent2 }
                }
                // the mark: a 270-degree meter, three quarters full
                Shape {
                    anchors.fill: parent
                    preferredRendererType: Shape.CurveRenderer
                    ShapePath {
                        strokeColor: Qt.rgba(1, 1, 1, 0.3); strokeWidth: 3.2; fillColor: "transparent"; capStyle: ShapePath.RoundCap
                        PathAngleArc { centerX: 17; centerY: 17.6; radiusX: 9.5; radiusY: 9.5; startAngle: 135; sweepAngle: 270 }
                    }
                    ShapePath {
                        strokeColor: "#FFFFFF"; strokeWidth: 3.2; fillColor: "transparent"; capStyle: ShapePath.RoundCap
                        PathAngleArc { centerX: 17; centerY: 17.6; radiusX: 9.5; radiusY: 9.5; startAngle: 135; sweepAngle: 190 }
                    }
                }
            }
            ColumnLayout {
                visible: rail.labels
                spacing: 0
                Layout.fillWidth: true
                Text {
                    text: "Cadence"
                    color: Theme.text
                    font.pixelSize: 17
                    font.weight: Font.Bold
                    font.letterSpacing: -0.3
                }
                Text {
                    text: qsTr("Quota Claude")
                    color: Theme.text3
                    font.pixelSize: Theme.fsMicro
                }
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
                implicitHeight: 42
                radius: 12
                color: sel ? Theme.accentSoft : (ma.containsMouse ? Theme.alpha(Theme.surface3, Theme.dark ? 0.55 : 0.6) : "transparent")
                Behavior on color { ColorAnimation { duration: Theme.durFast } }
                RowLayout {
                    anchors.fill: parent
                    anchors.leftMargin: rail.labels ? 12 : 0
                    spacing: 12
                    Icon {
                        name: item.modelData.icon
                        size: 20
                        stroke: item.sel ? 2.0 : 1.8
                        color: item.sel ? Theme.accent : (ma.containsMouse ? Theme.text : Theme.text2)
                        Layout.alignment: rail.labels ? Qt.AlignVCenter : Qt.AlignCenter
                        Layout.fillWidth: !rail.labels
                    }
                    Text {
                        visible: rail.labels
                        text: item.modelData.label
                        color: item.sel ? Theme.text : (ma.containsMouse ? Theme.text : Theme.text2)
                        font.pixelSize: Theme.fsBody + 1
                        font.weight: item.sel ? Font.DemiBold : Font.Medium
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
            radius: 14
            color: rail.labels ? (Theme.dark ? Theme.surface : Theme.surface2) : "transparent"
            border.width: rail.labels && Theme.dark ? 1 : 0
            border.color: Theme.border
            RowLayout {
                id: statusCol
                anchors.fill: parent
                anchors.margins: rail.labels ? 10 : 0
                anchors.leftMargin: rail.labels ? 14 : 0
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
                        font.weight: Font.DemiBold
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
