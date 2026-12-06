pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import Cadence

// Bottom tab bar for narrow windows (< 620 px), e.g. the handheld screen.
Rectangle {
    id: bar
    property var pages: []
    property string current: ""
    signal picked(string id)
    height: 62
    color: Theme.rail
    Rectangle { width: parent.width; height: 1; color: Theme.border }
    RowLayout {
        anchors.fill: parent
        anchors.topMargin: 1
        spacing: 0
        Repeater {
            model: bar.pages
            delegate: Item {
                id: it
                required property var modelData
                readonly property bool sel: bar.current === modelData.id
                Layout.fillWidth: true
                Layout.fillHeight: true
                Rectangle {
                    anchors.horizontalCenter: parent.horizontalCenter
                    y: 8
                    width: 46; height: 28; radius: 14
                    color: it.sel ? Theme.accentSoft : "transparent"
                    Icon { anchors.centerIn: parent; name: it.modelData.icon; size: 20; color: it.sel ? Theme.accent : Theme.text2 }
                }
                Text {
                    anchors.horizontalCenter: parent.horizontalCenter
                    y: 39
                    text: it.modelData.short || it.modelData.label
                    color: it.sel ? Theme.text : Theme.text3
                    font.pixelSize: Theme.fsMicro
                    font.weight: it.sel ? Font.DemiBold : Font.Normal
                }
                MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: bar.picked(it.modelData.id) }
            }
        }
    }
}
