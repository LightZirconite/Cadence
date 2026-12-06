import QtQuick
import QtQuick.Layouts
import Cadence

ColumnLayout {
    id: root
    property string icon: "info"
    property string title: ""
    property string text: ""
    spacing: 6
    Layout.fillWidth: true
    // explicit: otherwise the 380 px cap of the texts becomes the layout's maximum width and the
    // block is drawn narrow and left-aligned instead of centred in its card or page
    Layout.maximumWidth: Number.POSITIVE_INFINITY
    Layout.topMargin: 6
    Layout.bottomMargin: 6
    Rectangle {
        Layout.alignment: Qt.AlignHCenter
        width: 40; height: 40; radius: 20
        color: Theme.surface2
        Icon { anchors.centerIn: parent; name: root.icon; size: 20; color: Theme.text3 }
    }
    Text {
        Layout.alignment: Qt.AlignHCenter
        Layout.maximumWidth: 380
        visible: root.title.length > 0
        text: root.title
        color: Theme.text2
        font.pixelSize: Theme.fsBody
        font.weight: Font.DemiBold
        horizontalAlignment: Text.AlignHCenter
        wrapMode: Text.WordWrap
    }
    Text {
        Layout.alignment: Qt.AlignHCenter
        Layout.fillWidth: true
        Layout.maximumWidth: 380
        visible: root.text.length > 0
        text: root.text
        color: Theme.text3
        font.pixelSize: Theme.fsSmall
        horizontalAlignment: Text.AlignHCenter
        wrapMode: Text.WordWrap
        lineHeight: 1.2
    }
}
