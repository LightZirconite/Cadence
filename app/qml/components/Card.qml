import QtQuick
import QtQuick.Layouts
import Cadence

// Large rounded surface with a hairline border, an optional header and a column body.
Rectangle {
    id: card
    property string title: ""
    property string subtitle: ""
    property string info: ""
    property int padding: Theme.pad
    property alias header: headerExtra.data
    property color tint: "transparent"
    default property alias body: col.data
    property alias spacing: col.spacing

    color: Theme.surface
    radius: Theme.radius
    border.width: 1
    border.color: Theme.border
    implicitHeight: col.implicitHeight + padding * 2
    implicitWidth: col.implicitWidth + padding * 2
    Layout.fillWidth: true

    Rectangle {
        anchors.fill: parent
        radius: parent.radius
        color: card.tint
        visible: card.tint.a > 0
    }

    ColumnLayout {
        id: col
        // top-anchored: a card stretched by its row keeps its content packed at the top
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.margins: card.padding
        spacing: 14

        RowLayout {
            Layout.fillWidth: true
            visible: card.title.length > 0 || headerExtra.children.length > 0
            spacing: 8
            ColumnLayout {
                spacing: 2
                Layout.fillWidth: true
                RowLayout {
                    spacing: 6
                    Text {
                        text: card.title
                        visible: text.length > 0
                        color: Theme.text
                        font.pixelSize: Theme.fsH2
                        font.weight: Font.DemiBold
                        elide: Text.ElideRight
                        Layout.maximumWidth: col.width - headerExtra.implicitWidth - 40
                    }
                    InfoDot { text: card.info }
                }
                Text {
                    text: card.subtitle
                    visible: text.length > 0
                    color: Theme.text3
                    font.pixelSize: Theme.fsSmall
                    elide: Text.ElideRight
                    Layout.fillWidth: true
                }
            }
            Row {
                id: headerExtra
                spacing: 8
                Layout.alignment: Qt.AlignRight | Qt.AlignTop
            }
        }
    }
}
