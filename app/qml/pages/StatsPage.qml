pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import Cadence

// "Statistiques": everything Claude does not keep, over a chosen range.
Page {
    id: pg
    readonly property var d: Backend.dashboard
    readonly property var eng: d.engine || ({})
    readonly property var collector: d.collector || ({})
    property string range: "30"
    readonly property real to: Backend.now
    readonly property real from: range === "all" ? (collector.first_event_ts || to - 365 * 86400) : to - Number(range) * 86400
    readonly property var base: ({ from: Math.floor(pg.from), to: Math.floor(pg.to) })
    function args(extra) { return Object.assign({}, base, extra) }
    function familyOf(key) {
        for (const f of ["fable", "opus", "sonnet", "haiku"]) if (String(key).indexOf(f) >= 0) return f
        return String(key).indexOf("mythos") >= 0 ? "fable" : "other"
    }

    title: qsTr("Statistiques")
    subtitle: Backend.hasData ? qsTr("Du %1 au %2").arg(Fmt.day(pg.from)).arg(Fmt.day(pg.to)) : ""
    headerRight: [
        Segmented {
            compact: true
            model: [{ value: "7", label: qsTr("7 j") }, { value: "30", label: qsTr("30 j") }, { value: "90", label: qsTr("90 j") }, { value: "all", label: qsTr("Tout") }]
            current: pg.range
            onPicked: (v) => pg.range = v
        }
    ]

    ApiQuery { id: tok; method: "tokens"; args: pg.args({}) }
    ApiQuery { id: byModel; method: "breakdown"; args: pg.args({ by: "model", limit: 8 }) }
    ApiQuery { id: byEffort; method: "breakdown"; args: pg.args({ by: "effort", limit: 8 }) }
    ApiQuery { id: byProject; method: "breakdown"; args: pg.args({ by: "project", limit: 8 }) }
    ApiQuery { id: byEntry; method: "breakdown"; args: pg.args({ by: "entrypoint", limit: 8 }) }
    ApiQuery { id: heat; method: "heatmap"; args: ({ weeks: pg.range === "all" ? 26 : Math.max(1, Math.round(Number(pg.range) / 7)) }) }
    ApiQuery { id: topSessions; method: "sessions"; args: pg.args({ sort: "pts", limit: 10 }) }

    readonly property var tt: tok.data ? tok.data.total || {} : {}
    readonly property var bt: byModel.data ? byModel.data.total || {} : {}

    EmptyState { visible: !Backend.hasData; icon: "stats"; title: Backend.loading ? qsTr("Chargement…") : qsTr("Pas encore de données") }

    // ---- the quota itself, week by week: what Claude counted, cloud sessions included
    Card {
        id: weeksCard
        visible: Backend.hasData && weeks.length > 0
        title: qsTr("Ton quota, semaine par semaine")
        subtitle: qsTr("Niveau le plus haut du compteur Claude chaque semaine (toutes tes sessions, cloud compris)")
        info: qsTr("Ce que Claude a vraiment compté : la seule mesure qui voit aussi tes sessions dans le cloud, le web et le mobile. « Bloqué » : le compteur est resté à 100 % au moins une heure avant le reset.")
        readonly property var weeks: ((Backend.dashboard.engine || {}).windows || [])
            .filter(w => w.complete && w.observed_frac > 0.05 && w.peak_pct > 0).slice(0, 10)
        readonly property int blocked: weeks.filter(w => w.capped).length
        readonly property real avg: weeks.length ? weeks.reduce((a, w) => a + Math.min(100, w.peak_pct), 0) / weeks.length : 0
        RowLayout {
            spacing: 28
            Layout.fillWidth: true
            Answer { Layout.fillWidth: false; label: qsTr("Fin de semaine moyenne"); value: Fmt.pct(weeksCard.avg); detail: qsTr("sur %1 semaines mesurées").arg(weeksCard.weeks.length) }
            Answer {
                Layout.fillWidth: false
                label: qsTr("Semaines bloquées")
                value: weeksCard.blocked + " / " + weeksCard.weeks.length
                valueColor: weeksCard.blocked > 0 ? Theme.warn : Theme.ok
                detail: weeksCard.blocked > 0 ? qsTr("limite atteinte avant le reset") : qsTr("jamais bloqué")
            }
            Item { Layout.fillWidth: true }
        }
        BarList {
            max: 10
            rows: weeksCard.weeks.map(w => ({
                label: qsTr("Semaine du %1").arg(Fmt.day(w.start)),
                value: Math.min(100, w.peak_pct),
                display: Fmt.pct(Math.min(100, w.peak_pct)) + (w.capped ? qsTr(" · bloqué") : ""),
                sub: w.extra_resets > 0 ? qsTr("reset en cours de semaine") : (w.fillup_pts >= 2 ? qsTr("fin brûlée exprès : %1").arg(Fmt.pts(w.fillup_pts)) : ""),
                color: w.capped ? Theme.danger : (w.peak_pct >= 90 ? Theme.warn : Theme.accent)
            }))
        }
    }

    Text {
        visible: Backend.hasData
        text: qsTr("Le reste de la page ne voit que les sessions de cette machine (transcriptions locales) : les sessions dans le cloud, sur le web ou le mobile n'y figurent pas, seul le compteur ci-dessus les compte.")
        color: Theme.text3
        font.pixelSize: Theme.fsSmall
        wrapMode: Text.WordWrap
        Layout.fillWidth: true
    }

    GridLayout {
        visible: Backend.hasData
        columns: pg.wide ? 3 : 2
        columnSpacing: Theme.gap
        rowSpacing: Theme.gap
        Layout.fillWidth: true
        Tile { label: qsTr("Requêtes"); icon: "stats"; loading: !tok.data; value: Fmt.compact(pg.tt.requests); line1: qsTr("réponses de Claude"); help: qsTr("Nombre de requêtes uniques au modèle (les doublons des transcriptions sont retirés).") }
        Tile { label: qsTr("Jetons générés"); icon: "sparkle"; loading: !tok.data; value: Fmt.compact(pg.tt.output); line1: tok.data ? qsTr("%1 en moyenne par requête").arg(Fmt.compact(tok.data.avg_output_per_request)) : "" }
        Tile { label: qsTr("Valeur API"); icon: "euro"; loading: !tok.data; value: Fmt.usd(pg.tt.cost_usd); line1: qsTr("si c'était facturé à l'API"); help: qsTr("Coût de ces jetons au tarif public de l'API : ce que ton abonnement t'a évité de payer.") }
        Tile { label: qsTr("Heures de session"); icon: "clock"; loading: !byModel.data; value: Fmt.hours(pg.bt.session_hours); line1: qsTr("temps d'activité cumulé"); help: qsTr("Somme des heures où chaque conversation a été active ; trois sessions en parallèle pendant une heure comptent trois heures.") }
        Tile {
            readonly property real par: (pg.eng.modes || {}).parallelism || 0
            label: qsTr("Parallélisme"); icon: "agents"
            value: par > 0 ? Fmt.num(par, 1) : "—"; unit: par > 0 ? qsTr("sessions") : ""
            line1: par > 0 ? qsTr("en même temps quand tu es actif") : qsTr("pas encore mesuré (il faut quelques jours d'usage)")
            help: qsTr("Nombre moyen de conversations actives en même temps pendant tes heures d'activité.") }
        Tile {
            label: qsTr("Cache"); icon: "database"; loading: !tok.data
            value: tok.data ? Fmt.pct(tok.data.cache_hit_ratio * 100) : ""
            line1: qsTr("du contexte relu depuis le cache")
            progress: tok.data ? tok.data.cache_hit_ratio : null
            progressColor: Theme.ok
            help: qsTr("Part des jetons d'entrée servis par le cache de prompt. Plus c'est haut, moins chaque requête coûte.")
        }
    }

    Card {
        visible: Backend.hasData
        title: qsTr("Quand tu travailles")
        subtitle: heat.data ? (heat.data.weeks > 1 ? qsTr("Points moyens par heure et jour de semaine, sur %1 semaines") : qsTr("Points moyens par heure et jour de semaine, sur %1 semaine")).arg(heat.data.weeks) : ""
        info: qsTr("Plus la case est foncée, plus tu consommes à ce moment-là en moyenne. Sert aussi au rythme idéal : il suit tes heures habituelles.")
        Skeleton { visible: !heat.data; implicitHeight: 160 }
        Heatmap {
            visible: !!heat.data
            cells: heat.data ? heat.data.cells || [] : []
            maxValue: heat.data ? heat.data.max || 1 : 1
        }
    }

    GridLayout {
        visible: Backend.hasData
        columns: pg.wide ? 2 : 1
        columnSpacing: Theme.gap
        rowSpacing: Theme.gap
        Layout.fillWidth: true
        Card {
            Layout.fillWidth: true; Layout.fillHeight: true; Layout.alignment: Qt.AlignTop
            title: qsTr("Par modèle")
            info: qsTr("Points estimés depuis les jetons de cette machine (prix de chaque requête × taux points par dollar ajusté sur ton compteur). Les sessions dans le cloud n'y figurent pas.")
            Skeleton { visible: !byModel.data; implicitHeight: 120 }
            BarList {
                visible: !!byModel.data
                rows: byModel.data ? (byModel.data.rows || []).map(r => ({ label: r.label, family: pg.familyOf(r.key), value: r.pts, display: Fmt.pts(r.pts), sub: Fmt.usd(r.cost_usd) })) : []
            }
        }
        Card {
            Layout.fillWidth: true; Layout.fillHeight: true; Layout.alignment: Qt.AlignTop
            title: qsTr("Par niveau d'effort")
            info: qsTr("L'effort de raisonnement demandé au modèle. Plus il est élevé, plus chaque réponse coûte de points.")
            Skeleton { visible: !byEffort.data; implicitHeight: 120 }
            BarList {
                visible: !!byEffort.data
                rows: byEffort.data ? (byEffort.data.rows || []).map(r => ({ label: r.label, value: r.pts, display: Fmt.pts(r.pts), sub: Fmt.pct(r.share * 100) })) : []
            }
        }
        Card {
            Layout.fillWidth: true; Layout.fillHeight: true; Layout.alignment: Qt.AlignTop
            title: qsTr("Par projet")
            Skeleton { visible: !byProject.data; implicitHeight: 120 }
            BarList {
                visible: !!byProject.data
                rows: byProject.data ? (byProject.data.rows || []).map(r => ({ label: r.label, value: r.pts, display: Fmt.pts(r.pts), sub: Fmt.hours(r.session_hours) })) : []
            }
        }
        Card {
            Layout.fillWidth: true; Layout.fillHeight: true; Layout.alignment: Qt.AlignTop
            title: qsTr("Par point d'entrée")
            info: qsTr("D'où viennent les requêtes : Claude Desktop, le terminal, VS Code, des agents (SDK)…")
            Skeleton { visible: !byEntry.data; implicitHeight: 120 }
            BarList {
                visible: !!byEntry.data
                rows: byEntry.data ? (byEntry.data.rows || []).map(r => ({ label: r.label, value: r.pts, display: Fmt.pts(r.pts), sub: Fmt.pct(r.share * 100) })) : []
            }
        }
    }

    Card {
        id: tokCard
        visible: Backend.hasData
        title: qsTr("Classes de jetons")
        subtitle: qsTr("Ce que Claude lit et écrit")
        info: qsTr("Entrée : texte neuf envoyé au modèle. Sortie : ce qu'il génère. Écriture cache : contexte mis en cache (payé un peu plus cher). Lecture cache : contexte relu depuis le cache (presque gratuit).")
        readonly property real cw: (pg.tt.cache_write_5m || 0) + (pg.tt.cache_write_1h || 0)
        Skeleton { visible: !tok.data; implicitHeight: 40 }
        StackBar {
            visible: !!tok.data
            barHeight: 14
            segments: [
                { label: qsTr("Lecture cache"), value: pg.tt.cache_read || 0, color: Theme.mix(Theme.surface2, Theme.accent, 0.35), display: Fmt.compact(pg.tt.cache_read) },
                { label: qsTr("Écriture cache"), value: tokCard.cw, color: Theme.mix(Theme.surface2, Theme.accent, 0.6), display: Fmt.compact(tokCard.cw) },
                { label: qsTr("Entrée"), value: pg.tt.input || 0, color: Theme.mix(Theme.surface2, Theme.accent, 0.82), display: Fmt.compact(pg.tt.input) },
                { label: qsTr("Sortie"), value: pg.tt.output || 0, color: Theme.accent, display: Fmt.compact(pg.tt.output) }
            ]
        }
        GridLayout {
            visible: !!tok.data
            columns: pg.medium ? 5 : 3
            columnSpacing: 16
            rowSpacing: 6
            Layout.fillWidth: true
            Text { text: qsTr("Famille"); color: Theme.text3; font.pixelSize: Theme.fsMicro; Layout.fillWidth: true }
            Text { text: qsTr("Sortie"); color: Theme.text3; font.pixelSize: Theme.fsMicro; horizontalAlignment: Text.AlignRight; Layout.preferredWidth: 70 }
            Text { visible: pg.medium; text: qsTr("Lecture cache"); color: Theme.text3; font.pixelSize: Theme.fsMicro; horizontalAlignment: Text.AlignRight; Layout.preferredWidth: 90 }
            Text { visible: pg.medium; text: qsTr("Requêtes"); color: Theme.text3; font.pixelSize: Theme.fsMicro; horizontalAlignment: Text.AlignRight; Layout.preferredWidth: 70 }
            Text { text: qsTr("Valeur API"); color: Theme.text3; font.pixelSize: Theme.fsMicro; horizontalAlignment: Text.AlignRight; Layout.preferredWidth: 80 }
            Repeater {
                model: tok.data ? (tok.data.by_family || []).filter(f => f.requests > 0) : []
                delegate: Item {
                    id: famRow
                    required property var modelData
                    Layout.columnSpan: pg.medium ? 5 : 3
                    Layout.fillWidth: true
                    implicitHeight: 24
                    RowLayout {
                        anchors.fill: parent
                        spacing: 16
                        RowLayout { spacing: 8; Layout.fillWidth: true
                            FamilyDot { family: famRow.modelData.family }
                            Text { text: Fmt.family(famRow.modelData.family); color: Theme.text; font.pixelSize: Theme.fsSmall; Layout.fillWidth: true }
                        }
                        Text { text: Fmt.compact(famRow.modelData.output); color: Theme.text2; font.pixelSize: Theme.fsSmall; horizontalAlignment: Text.AlignRight; Layout.preferredWidth: 70 }
                        Text { visible: pg.medium; text: Fmt.compact(famRow.modelData.cache_read); color: Theme.text2; font.pixelSize: Theme.fsSmall; horizontalAlignment: Text.AlignRight; Layout.preferredWidth: 90 }
                        Text { visible: pg.medium; text: Fmt.compact(famRow.modelData.requests); color: Theme.text2; font.pixelSize: Theme.fsSmall; horizontalAlignment: Text.AlignRight; Layout.preferredWidth: 70 }
                        Text { text: Fmt.usd(famRow.modelData.cost_usd); color: Theme.text; font.pixelSize: Theme.fsSmall; font.weight: Font.Medium; horizontalAlignment: Text.AlignRight; Layout.preferredWidth: 80 }
                    }
                }
            }
        }
    }

    Card {
        visible: Backend.hasData
        title: qsTr("Sessions les plus coûteuses")
        subtitle: qsTr("Sur cette machine")
        Skeleton { visible: !topSessions.data; implicitHeight: 120 }
        EmptyState { visible: !!topSessions.data && (topSessions.data.rows || []).length === 0; icon: "agents"; text: qsTr("Aucune session sur cette période.") }
        Repeater {
            model: topSessions.data ? topSessions.data.rows || [] : []
            delegate: ColumnLayout {
                id: tr
                required property var modelData
                required property int index
                spacing: 8
                Layout.fillWidth: true
                Rectangle { visible: tr.index > 0; Layout.fillWidth: true; height: 1; color: Theme.border }
                RowLayout {
                    spacing: 12
                    Layout.fillWidth: true
                    Text { text: String(tr.index + 1); color: Theme.text3; font.pixelSize: Theme.fsSmall; Layout.preferredWidth: 16 }
                    ColumnLayout {
                        spacing: 2
                        Layout.fillWidth: true
                        Text { text: tr.modelData.title || qsTr("Session sans titre"); color: Theme.text; font.pixelSize: Theme.fsBody; elide: Text.ElideRight; Layout.fillWidth: true }
                        Text {
                            text: [tr.modelData.project, Fmt.day(tr.modelData.start), Fmt.mode(tr.modelData.mode), Fmt.entrypoint(tr.modelData.entrypoint)].filter(s => s && s.length).join(" · ")
                            color: Theme.text3; font.pixelSize: Theme.fsSmall; elide: Text.ElideRight; Layout.fillWidth: true
                        }
                    }
                    Text { visible: pg.medium; text: Fmt.hours(tr.modelData.session_hours); color: Theme.text2; font.pixelSize: Theme.fsSmall; horizontalAlignment: Text.AlignRight; Layout.preferredWidth: 50 }
                    Text { visible: pg.medium; text: Fmt.usd(tr.modelData.cost_usd); color: Theme.text2; font.pixelSize: Theme.fsSmall; horizontalAlignment: Text.AlignRight; Layout.preferredWidth: 64 }
                    Text { text: Fmt.pts(tr.modelData.pts); color: Theme.text; font.pixelSize: Theme.fsBody; font.weight: Font.DemiBold; horizontalAlignment: Text.AlignRight; Layout.preferredWidth: 60 }
                }
            }
        }
    }
    Text {
        visible: Backend.hasData
        text: qsTr("Les points sont estimés depuis les jetons de cette machine avec le taux de change appris (%1) ; l'usage hors de cette machine n'y figure pas.").arg((pg.eng.plan || {}).usd_per_point ? qsTr("≈ %1 par point").arg(Fmt.usd(pg.eng.plan.usd_per_point)) : qsTr("pas encore appris"))
        color: Theme.text3
        font.pixelSize: Theme.fsSmall
        wrapMode: Text.WordWrap
        Layout.fillWidth: true
    }
    Item { implicitHeight: 4 }
}
