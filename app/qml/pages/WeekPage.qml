pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import Cadence

// "Semaine": the current window hour by hour, and who consumed it.
Page {
    id: pg
    readonly property var d: Backend.dashboard
    readonly property var eng: d.engine || ({})
    readonly property var meters: eng.meters || []
    readonly property var primary: meters.find(m => m.key === "weekly_all") || meters[0] || null
    readonly property var today: d.today || ({})
    readonly property real from: primary ? primary.window_start : 0
    readonly property real to: Backend.now

    title: qsTr("Semaine")
    subtitle: primary ? qsTr("%1 · %2 utilisés, reset %3").arg(Fmt.range(primary.window_start, primary.window_end)).arg(Fmt.pct(primary.used_pct_est)).arg(Fmt.relative(primary.window_end, Backend.now)) : ""

    ApiQuery { id: tl; method: "timeline"; args: ({ from: pg.from, to: pg.to, bucket: "hour" }) }
    ApiQuery { id: byProject; method: "breakdown"; args: ({ from: pg.from, to: pg.to, by: "project", limit: 8 }) }
    ApiQuery { id: sess; method: "sessions"; args: ({ from: pg.from, to: pg.to, sort: "pts", limit: 8 }) }

    EmptyState {
        visible: !Backend.hasData
        icon: "week"
        title: Backend.loading ? qsTr("Chargement…") : qsTr("Pas encore de données")
    }

    // today and this week, as Claude counts them (cloud included), then what this machine saw
    GridLayout {
        visible: Backend.hasData
        columns: pg.wide ? 4 : 2
        columnSpacing: Theme.gap
        rowSpacing: Theme.gap
        Layout.fillWidth: true
        readonly property var burn: pg.primary ? pg.primary.burn || {} : {}
        readonly property real nl: pg.primary ? ((pg.primary.split || []).find(s => s.family === "non_local") || { pts: 0 }).pts : 0
        Tile {
            label: qsTr("Aujourd'hui"); icon: "calendar"
            value: Fmt.num(parent.burn.pts_today, 1); unit: qsTr("pts")
            line1: qsTr("au compteur, toutes sessions")
            help: qsTr("Points pris par le compteur hebdo depuis la bascule de la journée, cloud compris. 1 point = 1 % du quota de la semaine.")
        }
        Tile {
            label: qsTr("Cette semaine"); icon: "week"
            value: pg.primary ? Fmt.pct(pg.primary.used_pct_est) : "—"
            line1: pg.primary ? qsTr("reset %1").arg(Fmt.dateTime(pg.primary.window_end)) : ""
            help: qsTr("Le compteur hebdo tous modèles, tel que Claude le compte.")
        }
        Tile {
            label: qsTr("Hors de cette machine"); icon: "cloud"
            value: Fmt.num(parent.nl, 1); unit: qsTr("pts")
            line1: qsTr("cloud, web, mobile cette semaine")
            help: qsTr("Points que le compteur a pris sans transcription sur cet ordinateur : sessions Claude Code dans le cloud, claude.ai, mobile, autre machine.")
        }
        Tile {
            label: qsTr("Sur cette machine"); icon: "clock"
            value: Fmt.hours(pg.today.session_hours); line1: qsTr("de session aujourd'hui · %1 requêtes").arg(Fmt.compact(pg.today.requests))
            line2: qsTr("%1 au tarif API").arg(Fmt.usd(pg.today.cost_usd))
            help: qsTr("Ce que les transcriptions de cet ordinateur montrent pour aujourd'hui.")
        }
    }

    // day by day: points the meter took each day (cloud included)
    Card {
        visible: Backend.hasData && !!pg.primary && (pg.primary.days || []).length > 0
        title: qsTr("Jour par jour")
        subtitle: qsTr("Points pris par le compteur chaque jour, cloud compris, et le budget des jours à venir")
        info: qsTr("Jours passés et aujourd'hui : ce que le compteur a réellement pris. Jours à venir : le budget du plan pour finir la semaine à la cible.")
        BarList {
            max: 8
            rows: (pg.primary ? pg.primary.days || [] : []).map(d => ({
                label: d.when === "today" ? qsTr("Aujourd'hui") : d.label,
                value: d.when === "future" ? d.budget_pts : d.actual_pts,
                display: d.when === "future" ? qsTr("budget %1").arg(Fmt.num(d.budget_pts, 1)) : qsTr("%1 pts").arg(Fmt.num(d.actual_pts, 1)),
                sub: d.when === "future" ? qsTr("à venir") : (d.reset_used ? qsTr("reset utilisé") : d.mode === "away" ? qsTr("absent") : (d.mode === "intense" ? qsTr("à fond") : "")),
                color: d.when === "future" ? Theme.alpha(Theme.accent, 0.35) : (d.status === "over" ? Theme.warn : Theme.accent)
            }))
        }
    }

    Card {
        visible: Backend.hasData
        title: qsTr("Heure par heure")
        subtitle: qsTr("En haut le niveau du compteur, en bas les points de chaque heure par famille de modèles")
        info: qsTr("Les barres viennent des transcriptions de cette machine, converties en points, plus la part « hors de cette machine » déduite du compteur.")
        HourlyChart {
            Layout.fillWidth: true
            Layout.preferredHeight: pg.medium ? 340 : 280
            meter: pg.primary || ({})
            points: tl.data ? tl.data.points || [] : []
            visible: !tl.loading || tl.data
        }
        Legend {
            items: Theme.familyOrder.map(f => ({ label: Fmt.family(f), color: Theme.family(f) }))
                   .concat([{ label: qsTr("Rythme idéal"), color: Theme.text2, line: true, dashed: true }])
        }
    }

    GridLayout {
        visible: Backend.hasData
        columns: pg.wide ? 2 : 1
        columnSpacing: Theme.gap
        rowSpacing: Theme.gap
        Layout.fillWidth: true

        Card {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.alignment: Qt.AlignTop
            title: qsTr("Par projet")
            subtitle: qsTr("Sur cette machine, depuis le début de la semaine")
            info: (byProject.data && byProject.data.note) || qsTr("Estimation depuis les jetons de cette machine ; l'usage externe n'est pas compté.")
            Skeleton { visible: byProject.loading && !byProject.data; implicitHeight: 120 }
            Text { visible: byProject.error.length > 0; text: byProject.error; color: Theme.danger; font.pixelSize: Theme.fsSmall; wrapMode: Text.WordWrap; Layout.fillWidth: true }
            BarList {
                visible: !!byProject.data
                rows: byProject.data ? (byProject.data.rows || []).map(r => ({ label: r.label, value: r.pts, display: Fmt.pts(r.pts), sub: Fmt.usd(r.cost_usd) })) : []
            }
        }
        Card {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.alignment: Qt.AlignTop
            title: qsTr("Par session")
            subtitle: qsTr("Les conversations les plus gourmandes de cette machine")
            Skeleton { visible: sess.loading && !sess.data; implicitHeight: 120 }
            EmptyState { visible: !!sess.data && (sess.data.rows || []).length === 0; icon: "agents"; text: qsTr("Aucune session cette semaine.") }
            Repeater {
                model: sess.data ? (sess.data.rows || []).slice(0, 7) : []
                delegate: ColumnLayout {
                    id: sr
                    required property var modelData
                    required property int index
                    spacing: 8
                    Layout.fillWidth: true
                    Rectangle { visible: sr.index > 0; Layout.fillWidth: true; height: 1; color: Theme.border }
                    RowLayout {
                        spacing: 10
                        Layout.fillWidth: true
                        FamilyDot { family: (sr.modelData.mode || "").split(":")[0] }
                        ColumnLayout {
                            spacing: 2
                            Layout.fillWidth: true
                            Text { text: sr.modelData.title || qsTr("Session sans titre"); color: Theme.text; font.pixelSize: Theme.fsBody; elide: Text.ElideRight; Layout.fillWidth: true }
                            Text {
                                text: [sr.modelData.project, Fmt.mode(sr.modelData.mode), Fmt.hours(sr.modelData.session_hours),
                                       sr.modelData.agents > 0 ? (sr.modelData.agents > 1 ? qsTr("%1 agents") : qsTr("%1 agent")).arg(sr.modelData.agents) : ""].filter(s => s && s.length).join(" · ")
                                color: Theme.text3; font.pixelSize: Theme.fsSmall; elide: Text.ElideRight; Layout.fillWidth: true
                            }
                        }
                        ColumnLayout {
                            spacing: 2
                            Text { Layout.alignment: Qt.AlignRight; text: Fmt.pts(sr.modelData.pts); color: Theme.text; font.pixelSize: Theme.fsBody; font.weight: Font.DemiBold }
                            Text { Layout.alignment: Qt.AlignRight; text: Fmt.usd(sr.modelData.cost_usd); color: Theme.text3; font.pixelSize: Theme.fsSmall }
                        }
                    }
                }
            }
        }
    }

    Card {
        id: famCard
        visible: Backend.hasData && !!pg.primary
        title: qsTr("Par famille de modèles")
        subtitle: qsTr("Répartition des points de la semaine, usage externe compris")
        info: qsTr("« Hors de cette machine » : points pris par le compteur sans transcription locale (claude.ai, mobile, cloud, autre ordinateur).")
        readonly property var split: pg.primary ? (pg.primary.split || []).slice().sort((a, b) => Theme.familyOrder.indexOf(a.family) - Theme.familyOrder.indexOf(b.family)) : []
        readonly property real tot: split.reduce((s, x) => s + x.pts, 0)
        StackBar {
            barHeight: 14
            segments: famCard.split.map(s => ({ label: Fmt.family(s.family), value: s.pts, color: Theme.family(s.family),
                                                display: Fmt.pct(famCard.tot > 0 ? s.pts / famCard.tot * 100 : 0) }))
        }
        GridLayout {
            columns: pg.medium ? 3 : 2
            columnSpacing: 24
            rowSpacing: 10
            Layout.fillWidth: true
            Repeater {
                model: famCard.split.filter(s => s.pts > 0)
                delegate: RowLayout {
                    required property var modelData
                    spacing: 8
                    Layout.fillWidth: true
                    FamilyDot { family: parent.modelData.family }
                    Text { text: Fmt.family(parent.modelData.family); color: Theme.text2; font.pixelSize: Theme.fsSmall; Layout.fillWidth: true; elide: Text.ElideRight }
                    Text { text: Fmt.pts(parent.modelData.pts); color: Theme.text; font.pixelSize: Theme.fsSmall; font.weight: Font.DemiBold }
                    Text { visible: parent.modelData.cost_usd > 0; text: Fmt.usd(parent.modelData.cost_usd); color: Theme.text3; font.pixelSize: Theme.fsSmall }
                }
            }
        }
    }
    Item { implicitHeight: 4 }
}
