import QtQuick
import QtQuick.Controls.Basic as T
import Cadence

// Themed tooltip. Place it inside the item it explains and bind `visible` to a hover.
T.ToolTip {
    id: tip
    delay: Backend.animations ? 350 : 0
    timeout: -1
    padding: 10
    leftPadding: 12
    rightPadding: 12
    font.family: Theme.fontFamily
    font.pixelSize: Theme.fsSmall
    x: Math.max(-parent.mapToItem(null, 0, 0).x + 8, Math.min((parent.width - width) / 2,
         (parent.Window.width || 2000) - parent.mapToItem(null, 0, 0).x - width - 8))
    y: -height - 8
    contentItem: Text {
        text: tip.text
        font: tip.font
        color: Theme.text
        wrapMode: Text.WordWrap
        textFormat: Text.PlainText
        lineHeight: 1.15
    }
    width: Math.min(implicitWidth, 320)
    background: Rectangle {
        color: Theme.dark ? "#2A2D37" : "#FFFFFF"
        radius: 10
        border.width: 1
        border.color: Theme.borderStrong
    }
    enter: null
    exit: null
}
