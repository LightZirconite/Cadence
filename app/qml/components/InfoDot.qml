import QtQuick
import Cadence

// Small "i" that explains a figure in plain French on hover.
Item {
    id: root
    property string text: ""
    implicitWidth: 16
    implicitHeight: 16
    visible: text.length > 0
    Icon {
        anchors.centerIn: parent
        name: "info"
        size: 15
        stroke: 1.6
        color: hover.hovered ? Theme.text2 : Theme.text3
    }
    HoverHandler { id: hover; cursorShape: Qt.WhatsThisCursor }
    Tip { visible: hover.hovered; text: root.text }
}
