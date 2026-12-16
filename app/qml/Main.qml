import QtQuick
import QtQuick.Controls.Basic as T
import QtQuick.Layouts
import Cadence

T.ApplicationWindow {
    id: win
    title: "Cadence"
    width: 1180
    height: 760
    minimumWidth: 380
    minimumHeight: 560
    visible: false
    color: Theme.bg
    font.family: Theme.fontFamily

    property string page: Backend.initialPage || "overview"
    readonly property string navMode: width >= 900 ? "full" : (width >= 620 ? "icons" : "bottom")
    readonly property var pages: [
        { id: "overview", label: qsTr("Aujourd'hui"), short: qsTr("Aujourd'hui"), icon: "overview" },
        { id: "week", label: qsTr("Semaine"), short: qsTr("Semaine"), icon: "week" },
        { id: "history", label: qsTr("Historique"), short: qsTr("Historique"), icon: "history" },
        { id: "stats", label: qsTr("Statistiques"), short: qsTr("Stats"), icon: "stats" },
        { id: "plan", label: qsTr("Abonnement"), short: qsTr("Abonnement"), icon: "plan" },
        { id: "settings", label: qsTr("Réglages"), short: qsTr("Réglages"), icon: "settings" }
    ]
    readonly property var d: Backend.dashboard
    readonly property var collector: d.collector || ({})

    onClosing: (close) => {
        if (Backend.trayAvailable && Backend.closeToTray) {
            close.accepted = false
            win.hide()
        } else {
            Qt.quit()
        }
    }

    Shortcut { sequence: "Ctrl+1"; onActivated: win.page = "overview" }
    Shortcut { sequence: "Ctrl+2"; onActivated: win.page = "week" }
    Shortcut { sequence: "Ctrl+3"; onActivated: win.page = "history" }
    Shortcut { sequence: "Ctrl+4"; onActivated: win.page = "stats" }
    Shortcut { sequence: "Ctrl+5"; onActivated: win.page = "plan" }
    Shortcut { sequence: "Ctrl+6"; onActivated: win.page = "settings" }
    Shortcut { sequence: "Ctrl+R"; onActivated: Backend.refresh() }
    Shortcut {
        sequence: "Esc"
        onActivated: Backend.trayAvailable ? win.hide() : win.showMinimized()
    }
    Shortcut { sequences: [StandardKey.Quit]; onActivated: Qt.quit() }

    // a faint wash of the accent at the top of the content area
    Rectangle {
        x: win.navMode === "bottom" ? 0 : (win.navMode === "full" ? 228 : 76)
        width: parent.width - x
        height: 340
        gradient: Gradient {
            GradientStop { position: 0; color: Theme.alpha(Theme.accent, Theme.dark ? 0.075 : 0.06) }
            GradientStop { position: 1; color: Theme.alpha(Theme.accent, 0) }
        }
    }

    RowLayout {
        anchors.fill: parent
        spacing: 0

        NavRail {
            visible: win.navMode !== "bottom"
            labels: win.navMode === "full"
            pages: win.pages
            current: win.page
            Layout.fillHeight: true
            onPicked: (id) => win.page = id
            onRefresh: Backend.refresh()
        }

        ColumnLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 0

            // ---- global state banners
            ColumnLayout {
                id: banners
                Layout.fillWidth: true
                Layout.fillHeight: false
                Layout.maximumWidth: Math.min(1160, parent.width - 2 * bannerMargin)
                Layout.alignment: Qt.AlignHCenter
                Layout.topMargin: visibleChildren.length > 0 ? (win.navMode === "bottom" ? 12 : 20) : 0
                spacing: 10
                readonly property real bannerMargin: win.width < 620 ? 16 : (win.width < 900 ? 22 : 32)

                Banner {
                    visible: Backend.stale
                    tone: "warn"
                    title: qsTr("Le collecteur est arrêté")
                    text: {
                        const ts = win.collector.last_quota_ts
                        return qsTr("Dernière mesure %1%2. Les chiffres ne bougent plus tant qu'il ne tourne pas.")
                            .arg(Fmt.relative(ts, Backend.now))
                            .arg(ts ? " (" + Fmt.dateTime(ts) + ")" : "")
                    }
                    actionText: win.width < 620 ? qsTr("Démarrer") : qsTr("Démarrer le collecteur")
                    actionIcon: "play"
                    onAction: Backend.startCollector()
                }
                Banner {
                    readonly property var imp: win.collector.initial_import || ({})
                    visible: Backend.hasData && imp.done === false
                    tone: "info"
                    icon: "database"
                    title: qsTr("Import de l'historique en cours · %1 / %2 fichiers").arg(Fmt.num(imp.files_done)).arg(Fmt.num(imp.files_total))
                    text: qsTr("Cadence lit tes transcriptions une seule fois (souvent moins d'une minute). Les prévisions et les statistiques s'affineront dès la fin de l'import.")
                    progress: imp.files_total > 0 ? imp.files_done / imp.files_total : 0
                }
                Banner {
                    visible: Backend.lastError.length > 0
                    tone: "danger"
                    title: qsTr("Un problème est survenu")
                    text: Backend.lastError
                    closable: true
                    onClosed: Backend.clearError()
                }
            }

            Loader {
                id: pageLoader
                Layout.fillWidth: true
                Layout.fillHeight: true
                sourceComponent: {
                    switch (win.page) {
                    case "week": return cWeek
                    case "history": return cHistory
                    case "stats": return cStats
                    case "plan": return cPlan
                    case "settings": return cSettings
                    default: return cOverview
                    }
                }
            }

            BottomBar {
                visible: win.navMode === "bottom"
                Layout.fillWidth: true
                pages: win.pages
                current: win.page
                onPicked: (id) => win.page = id
            }
        }
    }

    Component { id: cOverview; OverviewPage {} }
    Component { id: cWeek; WeekPage {} }
    Component { id: cHistory; HistoryPage {} }
    Component { id: cStats; StatsPage {} }
    Component { id: cPlan; PlanPage {} }
    Component { id: cSettings; SettingsPage {} }

    // ---- toast
    Rectangle {
        id: toast
        property string text: ""
        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: parent.bottom
        anchors.bottomMargin: win.navMode === "bottom" ? 80 : 24
        width: Math.min(win.width - 32, toastText.implicitWidth + 36)
        height: toastText.implicitHeight + 20
        radius: 12
        color: Theme.dark ? "#2A2D37" : "#1A1D24"
        opacity: text.length > 0 ? 1 : 0
        visible: opacity > 0
        Behavior on opacity { NumberAnimation { duration: Theme.dur } }
        Text {
            id: toastText
            anchors.centerIn: parent
            width: Math.min(implicitWidth, win.width - 68)
            text: toast.text
            color: "#F2F3F6"
            font.pixelSize: Theme.fsBody
            wrapMode: Text.WordWrap
        }
        Timer { id: toastTimer; interval: 3500; onTriggered: toast.text = "" }
        Connections {
            target: Backend
            function onToast(message) { toast.text = message; toastTimer.restart() }
        }
    }
}
