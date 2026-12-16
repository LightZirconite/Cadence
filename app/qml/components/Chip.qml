import QtQuick
import Cadence

// Small pill. `tone` = ok|warn|danger|opportunity|info, or "" for a neutral chip.
Rectangle {
    id: chip
    property string text: ""
    property string tone: ""
    property string icon: ""
    property bool strong: false
    property string tip: ""
    property color dotColor: "transparent"
    readonly property color fg: tone.length ? Theme.tone(tone) : Theme.text2

    implicitHeight: 26
    implicitWidth: row.implicitWidth + 20
    radius: height / 2
    color: tone.length ? Theme.toneSoft(tone, strong ? 0.22 : undefined) : (Theme.dark ? Theme.surface2 : Theme.surface)
    border.width: tone.length ? 0 : 1
    border.color: Theme.border

    Row {
        id: row
        anchors.centerIn: parent
        spacing: 5
        Rectangle {
            visible: chip.dotColor.a > 0
            width: 7; height: 7; radius: 3.5
            color: chip.dotColor
            anchors.verticalCenter: parent.verticalCenter
        }
        Icon {
            visible: chip.icon.length > 0
            name: chip.icon
            size: 13
            stroke: 1.8
            color: chip.fg
            anchors.verticalCenter: parent.verticalCenter
        }
        Text {
            text: chip.text
            color: chip.tone.length ? chip.fg : Theme.text2
            font.pixelSize: Theme.fsSmall
            font.weight: Font.Medium
            anchors.verticalCenter: parent.verticalCenter
        }
    }
    HoverHandler { id: hh; enabled: chip.tip.length > 0 }
    Tip { visible: hh.hovered; text: chip.tip }
}
