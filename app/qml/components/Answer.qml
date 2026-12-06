import QtQuick
import QtQuick.Layouts
import Cadence

// One plain answer of the "Aujourd'hui" hero: a question-like label, a big value, one line of
// explanation, and an "i" with the details.
ColumnLayout {
    id: a
    property string label: ""
    property string value: ""
    property string detail: ""
    property string help: ""
    property color valueColor: Theme.text
    spacing: 2
    Layout.fillWidth: true

    RowLayout {
        spacing: 6
        Layout.fillWidth: true
        Text {
            text: a.label
            color: Theme.text2
            font.pixelSize: Theme.fsSmall
            font.weight: Font.Medium
        }
        InfoDot { text: a.help }
        Item { Layout.fillWidth: true }
    }
    Text {
        text: a.value
        color: a.valueColor
        font.pixelSize: 30
        font.weight: Font.DemiBold
        font.letterSpacing: -0.6
    }
    Text {
        visible: text.length > 0
        text: a.detail
        color: Theme.text3
        font.pixelSize: Theme.fsSmall
        wrapMode: Text.WordWrap
        Layout.fillWidth: true
    }
}
