import QtQuick
import QtQuick.Controls.Basic as T
import QtQuick.Layouts
import Cadence

// Scrollable page: title row, then a centred column of cards (max 1160 px).
Flickable {
    id: page
    objectName: "pageFlick"
    property string title: ""
    property string subtitle: ""
    property alias headerRight: hdrRight.data
    default property alias content: col.data
    readonly property real avail: width - 2 * margin
    readonly property real margin: width < 620 ? 16 : (width < 900 ? 24 : 36)
    readonly property bool wide: avail >= 860
    readonly property bool medium: avail >= 600
    readonly property real colWidth: Math.min(1160, avail)

    contentWidth: width
    contentHeight: outer.implicitHeight + margin * 2
    boundsBehavior: Flickable.StopAtBounds
    clip: true
    T.ScrollBar.vertical: T.ScrollBar {
        policy: page.contentHeight > page.height ? T.ScrollBar.AsNeeded : T.ScrollBar.AlwaysOff
        contentItem: Rectangle { implicitWidth: 6; radius: 3; color: Theme.alpha(Theme.text3, 0.4) }
    }

    ColumnLayout {
        id: outer
        x: (page.width - width) / 2
        y: page.margin
        width: page.colWidth
        spacing: Theme.gap

        GridLayout {
            readonly property bool stacked: page.colWidth < 720
            Layout.fillWidth: true
            visible: page.title.length > 0
            columns: stacked ? 1 : 2
            columnSpacing: 12
            rowSpacing: 10
            ColumnLayout {
                spacing: 3
                Layout.fillWidth: true
                Text {
                    text: page.title
                    color: Theme.text
                    font.pixelSize: page.width < 620 ? Theme.fsTitle - 3 : Theme.fsTitle
                    font.weight: Font.Bold
                    font.letterSpacing: -0.7
                }
                Text {
                    visible: page.subtitle.length > 0
                    text: page.subtitle
                    color: Theme.text3
                    font.pixelSize: Theme.fsBody + 0.5
                    Layout.fillWidth: true
                    wrapMode: Text.WordWrap
                }
            }
            Flow {
                id: hdrRight
                spacing: 8
                layoutDirection: parent.stacked ? Qt.LeftToRight : Qt.RightToLeft
                Layout.alignment: parent.stacked ? Qt.AlignLeft : (Qt.AlignRight | Qt.AlignVCenter)
                Layout.fillWidth: parent.stacked
                Layout.maximumWidth: parent.stacked ? page.colWidth : page.colWidth * 0.6
                Layout.preferredWidth: parent.stacked ? page.colWidth : chipsWidth
                readonly property real chipsWidth: {
                    let w = 0
                    for (const c of children) if (c.visible) w += c.implicitWidth + spacing
                    return Math.max(0, w - spacing)
                }
            }
        }

        ColumnLayout {
            id: col
            Layout.fillWidth: true
            spacing: Theme.gap
        }
    }
}
