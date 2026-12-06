pragma ComponentBehavior: Bound
import QtQuick
import Cadence

// "−  3,0 pts  +"
Rectangle {
    id: st
    property real value: 0
    property real step: 1
    property real from: 0
    property real to: 100
    property int decimals: 0
    property string suffix: ""
    property string display: ""
    signal modified(real value)

    implicitWidth: 150
    implicitHeight: 34
    radius: 10
    color: Theme.surface2
    border.width: 1
    border.color: Theme.border

    function bump(d) {
        const v = Math.min(to, Math.max(from, Math.round((value + d) / step) * step))
        if (v !== value) { value = v; modified(v) }
    }

    Repeater {
        model: [{ x: 0, d: -1, i: "minus" }, { x: 1, d: 1, i: "plus" }]
        delegate: Rectangle {
            required property var modelData
            width: 34; height: st.height
            x: modelData.x ? st.width - width : 0
            radius: 10
            color: ma.containsMouse ? Theme.surface3 : "transparent"
            opacity: (modelData.d < 0 ? st.value > st.from : st.value < st.to) ? 1 : 0.35
            Icon { anchors.centerIn: parent; name: parent.modelData.i; size: 15; color: Theme.text2 }
            MouseArea {
                id: ma
                anchors.fill: parent
                hoverEnabled: true
                cursorShape: Qt.PointingHandCursor
                onClicked: st.bump(parent.modelData.d * st.step)
            }
        }
    }
    Text {
        anchors.centerIn: parent
        text: st.display.length ? st.display : Fmt.num(st.value, st.decimals) + (st.suffix.length ? " " + st.suffix : "")
        color: Theme.text
        font.pixelSize: Theme.fsBody
        font.weight: Font.Medium
    }
}
