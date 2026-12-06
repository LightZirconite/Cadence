import QtQuick
import Cadence

// Flat button: kind = "primary" | "secondary" | "ghost" | "danger".
Rectangle {
    id: btn
    property string text: ""
    property string icon: ""
    property string kind: "secondary"
    property string tip: ""
    property bool compact: false
    signal clicked()

    readonly property color fg: kind === "primary" ? Theme.inkOnAccent
                              : kind === "danger" ? Theme.danger
                              : kind === "ghost" ? Theme.text2 : Theme.text
    implicitHeight: compact ? 30 : 36
    implicitWidth: row.implicitWidth + (text.length ? (compact ? 22 : 28) : (compact ? 14 : 18))
    radius: compact ? 8 : 10
    opacity: enabled ? 1 : 0.45
    color: kind === "primary" ? (area.pressed ? Qt.darker(Theme.accentFill, 1.15) : area.containsMouse ? Qt.lighter(Theme.accentFill, 1.08) : Theme.accentFill)
         : kind === "ghost" ? (area.containsMouse ? Theme.surface2 : "transparent")
         : (area.pressed ? Theme.surface3 : area.containsMouse ? Theme.surface3 : Theme.surface2)
    border.width: kind === "secondary" || kind === "danger" ? 1 : 0
    border.color: kind === "danger" ? Theme.alpha(Theme.danger, 0.4) : Theme.border
    Behavior on color { ColorAnimation { duration: Theme.durFast } }

    Row {
        id: row
        anchors.centerIn: parent
        spacing: 7
        Icon {
            visible: btn.icon.length > 0
            name: btn.icon
            size: btn.compact ? 15 : 16
            color: btn.fg
            anchors.verticalCenter: parent.verticalCenter
        }
        Text {
            visible: btn.text.length > 0
            text: btn.text
            color: btn.fg
            font.pixelSize: btn.compact ? Theme.fsSmall : Theme.fsBody
            font.weight: Font.Medium
            anchors.verticalCenter: parent.verticalCenter
        }
    }
    MouseArea {
        id: area
        anchors.fill: parent
        hoverEnabled: true
        enabled: btn.enabled
        cursorShape: Qt.PointingHandCursor
        onClicked: btn.clicked()
    }
    activeFocusOnTab: true
    Keys.onReturnPressed: btn.clicked()
    Keys.onSpacePressed: btn.clicked()
    Rectangle {
        anchors.fill: parent
        anchors.margins: -3
        radius: parent.radius + 3
        color: "transparent"
        border.width: 2
        border.color: Theme.alpha(Theme.accent, 0.6)
        visible: btn.activeFocus
    }
    Tip { visible: area.containsMouse && btn.tip.length > 0; text: btn.tip }
}
