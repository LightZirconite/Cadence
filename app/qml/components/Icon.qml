import QtQuick
import QtQuick.Shapes
import Cadence

// Stroke icons drawn from 24x24 path data, so they take any theme colour (no image tinting).
Item {
    id: root
    property string name: "info"
    property color color: Theme.text2
    property real size: 20
    property real stroke: 1.8
    implicitWidth: size
    implicitHeight: size

    readonly property var paths: ({
        "overview": "M12 14 L15.6 9.6 M4.3 18.6 A9 9 0 1 1 19.7 18.6",
        "week": "M4 20 H20 M7 16.5 V11 M12 16.5 V5.5 M17 16.5 V8.5",
        "history": "M4.2 13.5 A8 8 0 1 0 6.3 6.3 M3.5 3.8 V7.6 H7.3 M12 8 V12 L14.8 13.8",
        "stats": "M12 3.2 A8.8 8.8 0 1 0 20.8 12 H12 Z M15 2.9 A8.8 8.8 0 0 1 21.1 9 H15 Z",
        "plan": "M4.5 5.5 H19.5 A1.5 1.5 0 0 1 21 7 V17 A1.5 1.5 0 0 1 19.5 18.5 H4.5 A1.5 1.5 0 0 1 3 17 V7 A1.5 1.5 0 0 1 4.5 5.5 Z M3 10 H21 M7 14.5 H10.5",
        "settings": "M5 20 V13.5 M5 9.5 V4 M12 20 V11.5 M12 7.5 V4 M19 20 V15.5 M19 11.5 V4 M2.6 13.5 H7.4 M9.6 7.5 H14.4 M16.6 15.5 H21.4",
        "refresh": "M19.6 10.8 A7.8 7.8 0 1 0 17.8 16.6 M20 4.6 V10.8 H13.8",
        "info": "M12 3 A9 9 0 1 1 11.99 3 Z M12 11 V16.5 M12 7.6 V7.7",
        "check": "M5 12.5 L10 17 L19 7.5",
        "checkCircle": "M12 3 A9 9 0 1 1 11.99 3 Z M8 12.3 L10.8 15 L16 9.5",
        "alert": "M12 3.8 L21.2 19.5 H2.8 Z M12 9.8 V14 M12 16.6 V16.7",
        "x": "M6.5 6.5 L17.5 17.5 M17.5 6.5 L6.5 17.5",
        "xCircle": "M12 3 A9 9 0 1 1 11.99 3 Z M9 9 L15 15 M15 9 L9 15",
        "plus": "M12 5 V19 M5 12 H19",
        "minus": "M5.5 12 H18.5",
        "bolt": "M13 2.8 L5 13.4 H11.4 L10.6 21.2 L19 10.6 H12.6 Z",
        "calendar": "M5.5 5 H18.5 A1.5 1.5 0 0 1 20 6.5 V18.5 A1.5 1.5 0 0 1 18.5 20 H5.5 A1.5 1.5 0 0 1 4 18.5 V6.5 A1.5 1.5 0 0 1 5.5 5 Z M4 9.8 H20 M8.5 3 V6.6 M15.5 3 V6.6",
        "pace": "M3 17 L9 11 L13 15 L21 7 M15.2 7 H21 V12.8",
        "trendUp": "M3 17 L9 11 L13 15 L21 7 M15.2 7 H21 V12.8",
        "trendDown": "M3 7 L9 13 L13 9 L21 17 M15.2 17 H21 V11.2",
        "play": "M8 5.2 L18.5 12 L8 18.8 Z",
        "download": "M12 4 V15 M7.2 10.4 L12 15.2 L16.8 10.4 M5 20 H19",
        "agents": "M9 4 A3.5 3.5 0 1 1 8.99 4 Z M2.6 20 A6.4 6.4 0 0 1 15.4 20 M15.6 4.4 A3.4 3.4 0 0 1 15.6 10.6 M17.6 13.8 A6.4 6.4 0 0 1 21.4 20",
        "cloud": "M7 18.5 A4.5 4.5 0 0 1 6.4 9.6 A6 6 0 0 1 17.6 8.6 A4.9 4.9 0 0 1 17.4 18.5 Z",
        "chevronRight": "M9.5 6 L15.5 12 L9.5 18",
        "chevronLeft": "M14.5 6 L8.5 12 L14.5 18",
        "database": "M4 6 A8 2.8 0 1 0 20 6 A8 2.8 0 1 0 4 6 Z M4 6 V18 A8 2.8 0 0 0 20 18 V6 M4 12 A8 2.8 0 0 0 20 12",
        "trash": "M4 7 H20 M9.5 7 V4.5 H14.5 V7 M6.4 7 L7.4 20 H16.6 L17.6 7",
        "clock": "M12 3 A9 9 0 1 1 11.99 3 Z M12 7.5 V12 L15 14",
        "sparkle": "M12 3 L13.8 10.2 L21 12 L13.8 13.8 L12 21 L10.2 13.8 L3 12 L10.2 10.2 Z",
        "gauge": "M12 14 L15.6 9.6 M4.3 18.6 A9 9 0 1 1 19.7 18.6",
        "euro": "M17.5 6.2 A6.8 6.8 0 1 0 17.5 17.8 M4 10.2 H13 M4 13.8 H13",
        "bell": "M6 16.5 V11 A6 6 0 0 1 18 11 V16.5 L19.5 18 H4.5 Z M10 20.5 H14",
        "moon": "M20 14.5 A8 8 0 1 1 9.5 4 A6.4 6.4 0 0 0 20 14.5 Z",
        "dot": "M12 11 A1 1 0 1 1 11.99 11 Z"
    })

    Shape {
        id: shape
        width: 24
        height: 24
        scale: root.size / 24
        transformOrigin: Item.TopLeft
        preferredRendererType: Shape.CurveRenderer
        ShapePath {
            strokeColor: root.color
            strokeWidth: root.stroke * 24 / root.size
            fillColor: "transparent"
            capStyle: ShapePath.RoundCap
            joinStyle: ShapePath.RoundJoin
            PathSvg { path: root.paths[root.name] || root.paths["info"] }
        }
    }
}
