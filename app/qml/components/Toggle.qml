import QtQuick
import Cadence

Item {
    id: tg
    property bool checked: false
    signal toggled(bool value)
    implicitWidth: 40
    implicitHeight: 24
    activeFocusOnTab: true
    Keys.onSpacePressed: { checked = !checked; toggled(checked) }
    Rectangle {
        anchors.fill: parent
        radius: height / 2
        color: tg.checked ? Theme.accentFill : Theme.surface3
        border.width: tg.activeFocus ? 2 : 0
        border.color: Theme.alpha(Theme.accent, 0.6)
        Behavior on color { ColorAnimation { duration: Theme.durFast } }
        Rectangle {
            width: 18; height: 18; radius: 9
            y: 3
            x: tg.checked ? parent.width - width - 3 : 3
            color: "#FFFFFF"
            Behavior on x { NumberAnimation { duration: Theme.durFast; easing.type: Easing.OutCubic } }
        }
    }
    MouseArea {
        anchors.fill: parent
        cursorShape: Qt.PointingHandCursor
        onClicked: { tg.checked = !tg.checked; tg.toggled(tg.checked) }
    }
}
