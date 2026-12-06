import QtQuick
import Cadence

// Themed slider: a track, its filled part and a round handle. Click or drag anywhere on it;
// the arrow keys move by one step.
Item {
    id: sl
    property real from: 0
    property real to: 1
    property real step: 0
    property real value: 0
    signal moved(real value)

    readonly property real knob: 18
    readonly property real pos: to > from ? (Math.min(to, Math.max(from, value)) - from) / (to - from) : 0

    implicitWidth: 200
    implicitHeight: 28
    activeFocusOnTab: true

    function set(v) {
        if (step > 0) v = Math.round(v / step) * step
        v = Math.min(to, Math.max(from, v))
        if (v !== value) { value = v; moved(v) }
    }
    Keys.onLeftPressed: set(value - (step > 0 ? step : (to - from) / 20))
    Keys.onRightPressed: set(value + (step > 0 ? step : (to - from) / 20))

    Rectangle {
        x: sl.knob / 2
        width: parent.width - sl.knob
        height: 4
        radius: 2
        anchors.verticalCenter: parent.verticalCenter
        color: Theme.surface3
        Rectangle {
            width: parent.width * sl.pos
            height: parent.height
            radius: 2
            color: Theme.accent
        }
    }
    Rectangle {
        x: (parent.width - sl.knob) * sl.pos
        width: sl.knob
        height: sl.knob
        radius: sl.knob / 2
        anchors.verticalCenter: parent.verticalCenter
        color: Theme.dark ? "#ECEDF1" : "#FFFFFF"
        border.width: area.pressed || sl.activeFocus ? 2 : 1
        border.color: area.pressed || sl.activeFocus ? Theme.accent : Theme.borderStrong
    }
    MouseArea {
        id: area
        anchors.fill: parent
        hoverEnabled: true
        preventStealing: true
        cursorShape: Qt.PointingHandCursor
        function follow(x) { sl.set(sl.from + (sl.to - sl.from) * (x - sl.knob / 2) / Math.max(1, width - sl.knob)) }
        onPressed: (m) => { sl.forceActiveFocus(); follow(m.x) }
        onPositionChanged: (m) => { if (pressed) follow(m.x) }
    }
}
