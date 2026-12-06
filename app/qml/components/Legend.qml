pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import Cadence

// items: [{label, color, dashed?, line?}]
Flow {
    id: lg
    property var items: []
    spacing: 14
    Layout.fillWidth: true
    Repeater {
        model: lg.items
        delegate: Row {
            id: it
            required property var modelData
            spacing: 6
            Item {
                width: it.modelData.line ? 18 : 10
                height: 14
                anchors.verticalCenter: parent.verticalCenter
                Rectangle {
                    visible: !it.modelData.line
                    width: 10; height: 10; radius: 3
                    anchors.centerIn: parent
                    color: it.modelData.hatched ? Theme.alpha(it.modelData.color, 0.25) : it.modelData.color
                    border.width: it.modelData.hatched ? 1.4 : 0
                    border.color: it.modelData.color
                }
                Row {
                    visible: !!it.modelData.line
                    anchors.centerIn: parent
                    spacing: 2
                    Repeater {
                        model: it.modelData.dashed ? 3 : 1
                        Rectangle {
                            width: it.modelData.dashed ? 4.6 : 18
                            height: 2; radius: 1
                            color: it.modelData.color
                        }
                    }
                }
            }
            Text {
                text: it.modelData.label
                color: Theme.text2
                font.pixelSize: Theme.fsSmall
                anchors.verticalCenter: parent.verticalCenter
            }
        }
    }
}
