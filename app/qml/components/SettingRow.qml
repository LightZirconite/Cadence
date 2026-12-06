import QtQuick
import QtQuick.Layouts
import Cadence

// Label + explanation on the left, the control on the right (stacked when narrow).
GridLayout {
    id: sr
    property string label: ""
    property string description: ""
    property bool narrow: width < 380
    default property alias control: slot.data
    columns: narrow ? 1 : 2
    columnSpacing: 20
    rowSpacing: 8
    Layout.fillWidth: true
    ColumnLayout {
        spacing: 3
        Layout.fillWidth: true
        Text {
            text: sr.label
            color: Theme.text
            font.pixelSize: Theme.fsBody
            font.weight: Font.Medium
            Layout.fillWidth: true
            wrapMode: Text.WordWrap
        }
        Text {
            visible: sr.description.length > 0
            text: sr.description
            color: Theme.text3
            font.pixelSize: Theme.fsSmall
            Layout.fillWidth: true
            wrapMode: Text.WordWrap
            lineHeight: 1.15
        }
    }
    Row {
        id: slot
        spacing: 8
        Layout.alignment: sr.narrow ? Qt.AlignLeft : (Qt.AlignRight | Qt.AlignVCenter)
    }
}
