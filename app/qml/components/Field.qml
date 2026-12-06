import QtQuick
import QtQuick.Controls.Basic as T
import Cadence

T.TextField {
    id: f
    implicitHeight: 34
    implicitWidth: 160
    leftPadding: 12
    rightPadding: 12
    font.family: Theme.fontFamily
    font.pixelSize: Theme.fsBody
    color: Theme.text
    placeholderTextColor: Theme.text3
    selectionColor: Theme.accentFill
    selectedTextColor: "#FFFFFF"
    verticalAlignment: TextInput.AlignVCenter
    background: Rectangle {
        radius: 10
        color: Theme.surface2
        border.width: f.activeFocus ? 2 : 1
        border.color: f.activeFocus ? Theme.alpha(Theme.accent, 0.7) : Theme.border
    }
}
