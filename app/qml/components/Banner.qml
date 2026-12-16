import QtQuick
import QtQuick.Layouts
import Cadence

// Full-width tinted message with an optional action.
Rectangle {
    id: bn
    property string tone: "warn"
    property string icon: tone === "danger" || tone === "warn" ? "alert" : "info"
    property string title: ""
    property string text: ""
    property string actionText: ""
    property string actionIcon: ""
    property var progress: null
    property bool closable: false
    signal action()
    signal closed()

    Layout.fillWidth: true
    implicitHeight: lay.implicitHeight + 28
    radius: Theme.radius
    color: Theme.toneSoft(tone, Theme.dark ? 0.11 : 0.08)
    border.width: 1
    border.color: Theme.alpha(Theme.tone(tone), Theme.dark ? 0.28 : 0.25)

    RowLayout {
        id: lay
        anchors.fill: parent
        anchors.margins: 14
        anchors.leftMargin: 16
        spacing: 12
        Icon { name: bn.icon; size: 20; color: Theme.tone(bn.tone); Layout.alignment: Qt.AlignTop; Layout.topMargin: 1 }
        ColumnLayout {
            spacing: 3
            Layout.fillWidth: true
            Text {
                text: bn.title
                color: Theme.text
                font.pixelSize: Theme.fsBody
                font.weight: Font.DemiBold
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
            }
            Text {
                visible: bn.text.length > 0
                text: bn.text
                color: Theme.text2
                font.pixelSize: Theme.fsSmall
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
                lineHeight: 1.15
            }
            Rectangle {
                visible: bn.progress !== null
                Layout.fillWidth: true
                Layout.topMargin: 6
                height: 6; radius: 3
                color: Theme.alpha(Theme.tone(bn.tone), 0.16)
                Rectangle {
                    height: parent.height; radius: 3
                    width: parent.width * Math.min(1, Math.max(0, bn.progress || 0))
                    color: Theme.tone(bn.tone)
                }
            }
        }
        Button {
            visible: bn.actionText.length > 0
            text: bn.actionText
            icon: bn.actionIcon
            kind: "primary"
            compact: true
            onClicked: bn.action()
            Layout.alignment: Qt.AlignVCenter
        }
        Button {
            visible: bn.closable
            icon: "x"
            kind: "ghost"
            compact: true
            onClicked: bn.closed()
        }
    }
}
