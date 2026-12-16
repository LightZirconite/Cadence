import QtQuick
import QtQuick.Layouts
import Cadence

// One plain answer of the "Aujourd'hui" screen: an icon and a question-like label, a big value,
// one line of explanation, and an "i" with the details.
ColumnLayout {
    id: a
    property string label: ""
    property string value: ""
    property string detail: ""
    property string help: ""
    property string icon: ""
    property string tone: "info"
    property var progress: null      // 0..1, or null
    property color valueColor: Theme.text
    spacing: 4
    Layout.fillWidth: true

    RowLayout {
        spacing: 10
        Layout.fillWidth: true
        Layout.bottomMargin: 8
        Rectangle {
            visible: a.icon.length > 0
            implicitWidth: 32; implicitHeight: 32
            radius: 10
            color: Theme.toneSoft(a.tone, Theme.dark ? 0.15 : 0.11)
            Icon { anchors.centerIn: parent; name: a.icon; size: 17; stroke: 2; color: Theme.tone(a.tone) }
        }
        Text {
            text: a.label
            color: Theme.text2
            font.pixelSize: Theme.fsSmall + 0.5
            font.weight: Font.DemiBold
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
        }
        InfoDot { text: a.help; Layout.alignment: Qt.AlignTop | Qt.AlignRight }
    }
    Text {
        text: a.value
        color: a.valueColor
        font.pixelSize: 34
        font.weight: Font.Bold
        font.letterSpacing: -1
        Layout.fillWidth: true
        elide: Text.ElideRight
    }
    Rectangle {
        visible: a.progress !== null && a.progress !== undefined
        Layout.fillWidth: true
        Layout.topMargin: 4
        Layout.bottomMargin: 2
        height: 6; radius: 3
        color: Theme.track
        Rectangle {
            height: parent.height; radius: 3
            width: Math.max((a.progress || 0) > 0 ? 6 : 0, parent.width * Math.min(1, Math.max(0, a.progress || 0)))
            color: a.valueColor === Theme.warn ? Theme.warn : Theme.accent
            Behavior on width { NumberAnimation { duration: Theme.dur * 2; easing.type: Easing.OutCubic } }
        }
    }
    Text {
        visible: text.length > 0
        text: a.detail
        color: Theme.text3
        font.pixelSize: Theme.fsSmall + 0.5
        wrapMode: Text.WordWrap
        lineHeight: 1.15
        Layout.fillWidth: true
    }
}
