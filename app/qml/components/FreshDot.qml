import QtQuick
import Cadence

Item {
    implicitWidth: 10
    implicitHeight: 10
    Rectangle {
        anchors.centerIn: parent
        width: 14; height: 14; radius: 7
        color: Theme.toneSoft(FreshState.tone, 0.25)
        Rectangle { anchors.centerIn: parent; width: 8; height: 8; radius: 4; color: Theme.tone(FreshState.tone) }
    }
    HoverHandler { id: h }
    Tip { visible: h.hovered; text: FreshState.explanation }
}
