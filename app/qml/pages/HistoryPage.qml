pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import Cadence

// "Historique": one card per past window, the weekly trend and how the forecast evolved.
Page {
    id: pg
    readonly property var d: Backend.dashboard
    readonly property var eng: d.engine || ({})
    readonly property var windows: eng.windows || []
    readonly property var primary: (eng.meters || []).find(m => m.key === "weekly_all") || (eng.meters || [])[0] || null
    readonly property var complete: windows.filter(w => w.complete)
    property int selected: windows.length > 1 ? 1 : 0
    readonly property var sel: windows[selected] || null

    title: qsTr("Historique")
    // The mean only counts measured weeks: weeks rebuilt from local tokens alone miss everything
    // used elsewhere and would drag it down.
    readonly property var measured: complete.filter(w => !w.estimated)
    subtitle: complete.length > 0 ? (complete.length > 1 ? qsTr("%1 semaines terminées · moyenne %2") : qsTr("%1 semaine terminée · moyenne %2")).arg(complete.length).arg(measured.length > 0
              ? Fmt.pct(measured.reduce((s, w) => s + Math.min(100, w.final_pct - (w.fillup_pts || 0)), 0) / measured.length)
                + (measured.length < complete.length ? qsTr(" sur les %1 semaines mesurées").arg(measured.length) : "")
              : qsTr("inconnue (semaines reconstituées)"))
                                 : qsTr("Les semaines s'ajoutent ici à chaque reset")

    ApiQuery {
        id: flog
        method: "forecast-log"
        args: pg.sel ? ({ meter: "weekly_all", window_end: pg.sel.end }) : ({})
        auto: !!pg.sel
    }

    function select(i) {
        selected = i
        const y = detail.mapToItem(pg.contentItem, 0, 0).y - 16
        if (y < pg.contentY || y > pg.contentY + pg.height * 0.6) pg.contentY = Math.max(0, Math.min(y, pg.contentHeight - pg.height))
    }

    EmptyState { visible: !Backend.hasData; icon: "history"; title: Backend.loading ? qsTr("Chargement…") : qsTr("Pas encore de données") }

    Card {
        visible: Backend.hasData && pg.windows.length > 0
        title: qsTr("Demande par semaine")
        subtitle: qsTr("Points consommés par semaine, comparés à la limite · clique une barre pour le détail")
        info: qsTr("La demande compte tout ce qui a été consommé dans la semaine, même après un reset anticipé : elle peut dépasser 100 %. La part hachurée est ce qui a été brûlé exprès juste avant le reset : la demande réelle est la part pleine. Une semaine plafonnée est restée bloquée à 100 % : la vraie demande était plus haute.")
        TrendChart {
            Layout.fillWidth: true
            Layout.preferredHeight: 210
            windows: pg.windows
            currentForecast: pg.primary && pg.primary.forecast && pg.primary.forecast.method !== "none" ? pg.primary.forecast.p50 : null
            selected: pg.selected
            onPicked: (i) => pg.select(i)
        }
        Legend {
            items: [
                { label: qsTr("Semaine"), color: Theme.alpha(Theme.accent, 0.9) },
                { label: qsTr("Plafonnée à 100 %"), color: Theme.warn },
                { label: qsTr("Reconstituée (peu de mesures)"), color: Theme.alpha(Theme.accent, 0.4) },
                { label: qsTr("Reset anticipé"), color: Theme.opportunity },
                { label: qsTr("Brûlé avant le reset"), color: Theme.opportunity, hatched: true },
                { label: qsTr("Prévision en cours"), color: Theme.accent, line: true, dashed: true }
            ]
        }
    }

    Card {
        id: detail
        visible: Backend.hasData && !!pg.sel
        title: pg.sel ? qsTr("Évolution de la prévision · %1").arg(Fmt.range(pg.sel.start, pg.sel.end)) : ""
        subtitle: pg.sel ? (pg.sel.complete ? qsTr("Ce que Cadence prévoyait au fil de la semaine, et où elle a fini") : qsTr("Semaine en cours : prévisions successives jusqu'ici")) : ""
        info: qsTr("Chaque point est une prévision enregistrée (toutes les 30 min) : la zone couvre 8 chances sur 10, la ligne bleue est la valeur la plus probable, la ligne grise le compteur au même moment.")
        Skeleton { visible: flog.loading && !flog.data; implicitHeight: 200 }
        EmptyState {
            visible: !flog.loading && (!flog.data || (flog.data.points || []).length === 0)
            icon: "history"
            title: qsTr("Pas de prévisions enregistrées pour cette semaine")
            text: flog.error.length ? flog.error : qsTr("Cadence enregistre une prévision toutes les 15 minutes depuis son installation.")
        }
        ForecastLogChart {
            visible: !!flog.data && (flog.data.points || []).length > 0
            Layout.fillWidth: true
            Layout.preferredHeight: 210
            log: flog.data
        }
        Legend {
            visible: !!flog.data && (flog.data.points || []).length > 0
            items: [
                { label: qsTr("Prévision la plus probable"), color: Theme.accent, line: true },
                { label: qsTr("8 chances sur 10"), color: Theme.alpha(Theme.accent, 0.35) },
                { label: qsTr("Compteur"), color: Theme.text2, line: true },
                { label: qsTr("Valeur finale"), color: Theme.ok, line: true, dashed: true }
            ]
        }
        Text {
            readonly property var pts: flog.data ? flog.data.points || [] : []
            readonly property var at72: pts.find(p => p.ts - pg.sel.start >= 72 * 3600)
            visible: !!(pg.sel && pg.sel.complete && at72 && flog.data.final_pct !== null)
            text: at72 ? qsTr("Au bout de 3 jours, la prévision disait %1 (entre %2 et %3) ; la semaine a fini à %4.").arg(Fmt.pct(at72.p50)).arg(Fmt.num(at72.p10)).arg(Fmt.num(at72.p90)).arg(Fmt.pct(flog.data.final_pct)) : ""
            color: Theme.text2
            font.pixelSize: Theme.fsBody
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
        }
    }

    GridLayout {
        visible: Backend.hasData
        columns: pg.wide ? 3 : (pg.medium ? 2 : 1)
        columnSpacing: Theme.gap
        rowSpacing: Theme.gap
        Layout.fillWidth: true
        Repeater {
            model: pg.windows
            delegate: Card {
                id: wc
                required property var modelData
                required property int index
                readonly property var w: modelData
                readonly property real fill: Math.min(w.final_pct, w.fillup_pts || 0)
                readonly property real organic: w.final_pct - fill
                readonly property real nlShare: w.final_pct > 0 ? w.non_local_pts / w.final_pct : 0
                readonly property bool isSel: pg.selected === index
                Layout.fillWidth: true
                Layout.preferredWidth: 300
                padding: 18
                spacing: 10
                border.color: isSel ? Theme.alpha(Theme.accent, 0.7) : (hov.hovered ? Theme.borderStrong : Theme.border)
                HoverHandler { id: hov; cursorShape: Qt.PointingHandCursor }
                TapHandler { onTapped: pg.select(wc.index) }

                RowLayout {
                    Layout.fillWidth: true
                    spacing: 8
                    Text {
                        text: Fmt.range(wc.w.start, wc.w.end)
                        color: Theme.text
                        font.pixelSize: Theme.fsBody
                        font.weight: Font.DemiBold
                        Layout.fillWidth: true
                        elide: Text.ElideRight
                    }
                    Chip { text: Fmt.regime(wc.w.regime); implicitHeight: 22; tone: wc.w.regime === "free" ? "opportunity" : "" }
                }
                RowLayout {
                    Layout.fillWidth: true
                    spacing: 14
                    ColumnLayout {
                        spacing: 0
                        Text {
                            text: Fmt.pct(wc.organic)
                            color: wc.organic >= 100 ? Theme.warn : Theme.text
                            font.pixelSize: 28
                            font.weight: Font.DemiBold
                            font.letterSpacing: -0.5
                        }
                        Text { text: wc.w.complete ? qsTr("demande") : qsTr("jusqu'ici"); color: Theme.text3; font.pixelSize: Theme.fsSmall }
                        Text {
                            visible: wc.fill >= 1
                            text: qsTr("+ %1 brûlés").arg(Fmt.pct(wc.fill))
                            color: Theme.opportunity
                            font.pixelSize: Theme.fsSmall
                            font.weight: Font.Medium
                            HoverHandler { id: fh }
                            Tip { visible: fh.hovered; text: qsTr("Points brûlés exprès dans les dernières heures avant le reset, pour ne pas perdre ce qui restait. Ils ne comptent pas dans la demande utilisée pour les prévisions.") }
                        }
                    }
                    Sparkline {
                        Layout.fillWidth: true
                        Layout.preferredHeight: 48
                        values: wc.w.curve || []
                        maxValue: Math.max(100, wc.w.final_pct)
                        color: wc.w.capped ? Theme.warn : Theme.accent
                    }
                }
                Flow {
                    Layout.fillWidth: true
                    spacing: 6
                    Chip { visible: !wc.w.complete; text: qsTr("en cours"); tone: "info"; implicitHeight: 22 }
                    Chip { visible: wc.w.capped; text: qsTr("plafonnée"); tone: "warn"; implicitHeight: 22; tip: qsTr("Le compteur est resté à 100 % au moins une heure : la vraie demande était plus haute.") }
                    Chip { visible: wc.w.extra_resets > 0; text: qsTr("reset anticipé"); tone: "opportunity"; implicitHeight: 22; tip: qsTr("Le compteur a été remis à zéro avant la date prévue.") }
                    Chip { visible: wc.w.estimated; text: qsTr("estimée"); implicitHeight: 22; tip: qsTr("Peu de mesures cette semaine-là (%1 des heures) : la courbe est reconstituée.").arg(Fmt.pct(wc.w.observed_frac * 100)) }
                }
                Rectangle { Layout.fillWidth: true; height: 1; color: Theme.border }
                GridLayout {
                    columns: 3
                    columnSpacing: 8
                    rowSpacing: 2
                    Layout.fillWidth: true
                    Repeater {
                        model: [
                            { k: qsTr("Pic"), v: Fmt.pct(wc.w.peak_pct) },
                            { k: qsTr("Hors machine"), v: Fmt.pct(wc.nlShare * 100) },
                            { k: qsTr("Valeur API"), v: Fmt.usd(wc.w.cost_usd) }
                        ]
                        delegate: ColumnLayout {
                            required property var modelData
                            spacing: 1
                            Layout.fillWidth: true
                            Text { text: parent.modelData.k; color: Theme.text3; font.pixelSize: Theme.fsMicro }
                            Text { text: parent.modelData.v; color: Theme.text; font.pixelSize: Theme.fsSmall; font.weight: Font.Medium }
                        }
                    }
                }
            }
        }
    }
    EmptyState {
        visible: Backend.hasData && pg.complete.length === 0
        icon: "history"
        title: qsTr("Pas encore de semaine terminée")
        text: qsTr("Chaque reset ajoute une semaine ici. Les prévisions s'améliorent à mesure que l'historique grandit.")
    }
    Item { implicitHeight: 4 }
}
