import QtQuick
import QtQuick.Shapes
import Cadence

// 270-degree gauge: used part in the tone colour, outer band = forecast p10–p90 with a marker at
// p50, a tick for the ideal pace. Values above 100 are pinned to the end of the arc.
Item {
    id: g
    property real value: 0
    property var p10: null
    property var p50: null
    property var p90: null
    property var ideal: null
    property color toneColor: Theme.accent
    property color trackColor: Theme.track
    property real thickness: 16
    property string centerText: Fmt.pct(value)
    property string subText: ""
    // quieter second line under subText
    property string noteText: ""
    property string topText: ""
    property real centerSize: Theme.fsDisplay
    property bool muted: false

    implicitWidth: 240
    implicitHeight: 240

    readonly property real cx: width / 2
    readonly property real cy: height / 2 + height * 0.02
    readonly property real bandGap: thickness * 0.45 + 3
    readonly property real r: Math.min(width, height) / 2 - thickness / 2 - bandGap - 4
    readonly property real rBand: r + thickness / 2 + bandGap
    readonly property bool hasForecast: p50 !== null && p50 !== undefined && p10 !== null && p90 !== null

    property real shown: value
    Behavior on shown { NumberAnimation { duration: Theme.dur * 2; easing.type: Easing.OutCubic } }

    function ang(v) { return 135 + 270 * Math.max(0, Math.min(100, v)) / 100 }

    Shape {
        anchors.fill: parent
        preferredRendererType: Shape.CurveRenderer
        // track
        ShapePath {
            strokeColor: g.trackColor
            strokeWidth: g.thickness
            fillColor: "transparent"
            capStyle: ShapePath.RoundCap
            PathAngleArc { centerX: g.cx; centerY: g.cy; radiusX: g.r; radiusY: g.r; startAngle: 135; sweepAngle: 270 }
        }
        // forecast band p10–p90 (outer, thin)
        ShapePath {
            strokeColor: g.hasForecast ? Theme.alpha(g.toneColor, Theme.dark ? 0.5 : 0.42) : "transparent"
            strokeWidth: Math.max(4, g.thickness * 0.42)
            fillColor: "transparent"
            capStyle: ShapePath.RoundCap
            PathAngleArc {
                centerX: g.cx; centerY: g.cy; radiusX: g.rBand; radiusY: g.rBand
                startAngle: g.hasForecast ? g.ang(g.p10) : 135
                sweepAngle: g.hasForecast ? Math.max(0.5, g.ang(g.p90) - g.ang(g.p10)) : 0
            }
        }
        // soft halo under the used part (large gauges only)
        ShapePath {
            strokeColor: g.shown > 0.2 && g.thickness >= 10 && !g.muted ? Theme.alpha(g.toneColor, Theme.dark ? 0.16 : 0.12) : "transparent"
            strokeWidth: g.thickness * 1.9
            fillColor: "transparent"
            capStyle: ShapePath.RoundCap
            PathAngleArc {
                centerX: g.cx; centerY: g.cy; radiusX: g.r; radiusY: g.r
                startAngle: 135
                sweepAngle: Math.max(0.01, 270 * Math.max(0, Math.min(100, g.shown)) / 100)
            }
        }
        // used
        ShapePath {
            strokeColor: g.shown > 0.2 ? (g.muted ? Theme.text3 : g.toneColor) : "transparent"
            strokeWidth: g.thickness
            fillColor: "transparent"
            capStyle: ShapePath.RoundCap
            PathAngleArc {
                centerX: g.cx; centerY: g.cy; radiusX: g.r; radiusY: g.r
                startAngle: 135
                sweepAngle: Math.max(0.01, 270 * Math.max(0, Math.min(100, g.shown)) / 100)
            }
        }
    }

    // ideal pace tick across the ring
    Item {
        visible: g.ideal !== null && g.ideal !== undefined
        x: g.cx; y: g.cy
        rotation: g.ang(g.ideal || 0)
        Rectangle {
            x: g.r - g.thickness / 2 - 4
            y: -1.25
            width: g.thickness + 8
            height: 2.5
            radius: 1.25
            color: Theme.text
            opacity: 0.9
        }
    }
    // p50 marker on the band
    Item {
        visible: g.hasForecast
        x: g.cx; y: g.cy
        rotation: g.ang(g.p50 || 0)
        Rectangle {
            readonly property real d: Math.max(10, g.thickness * 0.62)
            x: g.rBand - d / 2
            y: -d / 2
            width: d; height: d; radius: d / 2
            color: (g.p50 || 0) > 100 ? Theme.danger : g.toneColor
            border.width: 2.5
            border.color: Theme.surface
        }
    }

    Column {
        anchors.centerIn: parent
        anchors.verticalCenterOffset: g.height * 0.01
        spacing: 2
        width: g.r * 1.6
        Text {
            visible: g.topText.length > 0
            width: parent.width
            text: g.topText
            color: Theme.text3
            font.pixelSize: Math.max(11, g.centerSize * 0.27)
            horizontalAlignment: Text.AlignHCenter
            elide: Text.ElideRight
        }
        Text {
            width: parent.width
            text: g.centerText
            color: Theme.text
            font.pixelSize: g.centerSize
            font.weight: Font.Bold
            font.letterSpacing: -g.centerSize * 0.035
            horizontalAlignment: Text.AlignHCenter
        }
        Text {
            visible: g.subText.length > 0
            width: parent.width
            text: g.subText
            color: Theme.text2
            font.pixelSize: Math.max(11, g.centerSize * 0.29)
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.WordWrap
            maximumLineCount: 2
        }
        Text {
            visible: g.noteText.length > 0
            width: parent.width
            text: g.noteText
            color: Theme.text3
            font.pixelSize: Math.max(10.5, g.centerSize * 0.25)
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.WordWrap
            maximumLineCount: 2
        }
    }
}
