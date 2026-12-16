pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import Cadence
import "sim.js" as Sim

// "Et si…": choose a model, an effort level, hours per day and parallel sessions, and read at
// once where each meter that mode touches would end the week. Computed here (sim.js) from the
// measured rates of `modes.rows`, the current meter values and the days left in the plan: the
// tool to pick a model and an effort before starting work.
Card {
    id: sim
    property var meters: []
    property var modes: ({})
    property real now: 0

    readonly property var efforts: ["low", "medium", "high", "xhigh", "max", "unknown"]
    // modes whose cost is known
    readonly property var rows: (modes.rows || []).filter(r => (r.rates || []).some(x => x.pts_per_h > 0))
    readonly property var families: rows.map(r => r.family).filter((f, i, a) => a.indexOf(f) === i)
    readonly property var familyRows: rows.filter(r => r.family === family)
                                          .sort((a, b) => efforts.indexOf(a.effort) - efforts.indexOf(b.effort))
    readonly property var row: familyRows.find(r => r.effort === effort) || null
    readonly property var primary: meters.find(m => m.key === "weekly_all") || meters[0] || null
    readonly property real target: primary && primary.pace ? primary.pace.target_pct : 97
    // The user's usual session-hours on a normal day: what the engine expects until the reset,
    // over the days left counted like the simulation counts them (so that the default setting
    // gives back the engine's own expectation).
    readonly property real usualHours: {
        const expected = primary && primary.pace ? primary.pace.expected_session_h_remaining || 0 : 0
        let days = 0
        if (primary) for (const w of Sim.dayWeights(primary, now)) days += w.weight
        if (!(expected > 0) || days < 0.05) return 4
        return Math.min(12, Math.max(0.5, Math.round(expected / days * 2) / 2))
    }

    property string family: ""
    property string effort: ""
    property real hours: usualHours   // follows the usual value until the user moves the slider
    property int sessions: 1

    readonly property var results: {
        if (!row) return []
        const out = []
        for (const r of row.rates || []) {
            const m = meters.find(x => x.key === r.meter)
            if (!m || !(r.pts_per_h > 0)) continue
            const p = Sim.project(m, r.pts_per_h, hours, sessions, now)
            out.push({ meter: m, end: p.end, hit: p.hit, sessionHours: p.sessionHours,
                       tone: p.hit !== null ? "danger" : (p.end > target + 0.05 ? "warn" : "ok") })
        }
        return out
    }
    readonly property real sessionHours: results.length ? results[0].sessionHours : 0

    function pickDefault() {
        if (rows.some(r => r.family === family && r.effort === effort)) return
        const d = rows.find(r => r.mode === modes.recommended) || rows.find(r => r.mode === modes.current) || rows[0]
        family = d ? d.family : ""
        effort = d ? d.effort : ""
    }
    function pickFamily(f) {
        family = f
        if (familyRows.some(r => r.effort === effort)) return
        // closest effort level that exists for this model
        const want = efforts.indexOf(effort)
        let best = null
        for (const r of familyRows)
            if (best === null || Math.abs(efforts.indexOf(r.effort) - want) < Math.abs(efforts.indexOf(best.effort) - want)) best = r
        effort = best ? best.effort : ""
    }
    onRowsChanged: pickDefault()
    Component.onCompleted: pickDefault()

    function join(a) { return a.length < 2 ? a.join("") : a.slice(0, -1).join(", ") + qsTr(" et ") + a[a.length - 1] }
    function hitText(ts) {
        const t = Math.round(ts / 3600) * 3600
        const day = Fmt.isoDate(t) === Fmt.isoDate(now) ? qsTr("aujourd'hui") : Fmt.dayLong(t).split(" ")[0]
        return qsTr("100 % atteint %1 vers %2").arg(day).arg(Fmt.time(t))
    }
    function shortName(m) { return m.key === "weekly_all" ? qsTr("Tous modèles") : String(m.label).replace(/^(Hebdo|Weekly) · /, "") }

    title: qsTr("Et si…")
    subtitle: qsTr("Teste un modèle, un effort et un rythme")
    info: qsTr("Simulation rapide : heures par jour × sessions en parallèle × ce que le mode coûte par heure de session (mesuré sur tes semaines), ajouté à tes compteurs actuels pour chaque jour restant. Un jour « absent » compte pour zéro, un jour « à fond » pour le double, aujourd'hui pour ce qu'il en reste. Les heures sont placées à tes heures habituelles, d'où le moment où 100 % serait atteint.")

    // One choice among a few: pills that wrap on a narrow card, whatever their number.
    component Choice: Flow {
        id: ch
        property var model: []      // [{ value, label, family }], `family` adds its colour dot
        property var current
        signal picked(var value)
        spacing: 6
        Repeater {
            model: ch.model
            delegate: Rectangle {
                id: pill
                required property var modelData
                readonly property bool sel: modelData.value === ch.current
                width: pillRow.implicitWidth + 22
                height: 28
                radius: 9
                color: sel ? Theme.accentSoft : (pillArea.containsMouse ? Theme.surface3 : Theme.surface2)
                border.width: 1
                border.color: sel ? Theme.alpha(Theme.accent, 0.55) : Theme.border
                Row {
                    id: pillRow
                    anchors.centerIn: parent
                    spacing: 6
                    FamilyDot {
                        visible: !!pill.modelData.family
                        family: pill.modelData.family || ""
                        anchors.verticalCenter: parent.verticalCenter
                    }
                    Text {
                        text: pill.modelData.label
                        color: pill.sel ? Theme.text : Theme.text2
                        font.pixelSize: Theme.fsSmall
                        font.weight: pill.sel ? Font.DemiBold : Font.Normal
                        anchors.verticalCenter: parent.verticalCenter
                    }
                }
                MouseArea {
                    id: pillArea
                    anchors.fill: parent
                    hoverEnabled: true
                    cursorShape: Qt.PointingHandCursor
                    onClicked: ch.picked(pill.modelData.value)
                }
            }
        }
    }

    EmptyState {
        visible: sim.rows.length === 0
        icon: "gauge"
        title: qsTr("Pas encore assez d'historique")
        text: qsTr("Le simulateur a besoin du coût mesuré d'au moins un mode.")
    }

    GridLayout {
        visible: sim.rows.length > 0
        Layout.fillWidth: true
        columns: sim.width >= 760 ? 2 : 1
        columnSpacing: 28
        rowSpacing: 18

        // ---- the choice
        GridLayout {
            id: form
            Layout.fillWidth: true
            Layout.alignment: Qt.AlignTop
            Layout.preferredWidth: 380
            readonly property bool stacked: width < 400
            columns: stacked ? 1 : 2
            columnSpacing: 14
            rowSpacing: stacked ? 6 : 12

            Text { text: qsTr("Modèle"); color: Theme.text2; font.pixelSize: Theme.fsSmall; Layout.topMargin: form.stacked ? 4 : 0 }
            Choice {
                Layout.fillWidth: true
                model: sim.families.map(f => ({ value: f, label: Fmt.family(f), family: f }))
                current: sim.family
                onPicked: (v) => sim.pickFamily(v)
            }

            Text { text: qsTr("Effort"); color: Theme.text2; font.pixelSize: Theme.fsSmall; Layout.topMargin: form.stacked ? 4 : 0 }
            Choice {
                Layout.fillWidth: true
                model: sim.familyRows.map(r => ({ value: r.effort, label: Fmt.effort(r.effort) + (r.estimated ? " ≈" : "") }))
                current: sim.effort
                onPicked: (v) => sim.effort = v
            }

            Text { text: qsTr("Heures par jour"); color: Theme.text2; font.pixelSize: Theme.fsSmall; Layout.topMargin: form.stacked ? 4 : 0 }
            RowLayout {
                Layout.fillWidth: true
                spacing: 10
                Slider {
                    Layout.fillWidth: true
                    from: 0
                    to: 12
                    step: 0.5
                    value: sim.hours
                    onMoved: (v) => sim.hours = v
                }
                Text {
                    text: qsTr("%1 h").arg(Fmt.num(sim.hours, sim.hours % 1 === 0 ? 0 : 1))
                    color: Theme.text
                    font.pixelSize: Theme.fsBody
                    font.weight: Font.DemiBold
                    horizontalAlignment: Text.AlignRight
                    Layout.preferredWidth: 40
                }
            }

            Text { text: qsTr("Sessions en parallèle"); color: Theme.text2; font.pixelSize: Theme.fsSmall; Layout.topMargin: form.stacked ? 4 : 0 }
            Stepper {
                implicitWidth: 156
                implicitHeight: 30
                from: 1
                to: 6
                step: 1
                value: sim.sessions
                display: sim.sessions > 1 ? qsTr("%1 sessions").arg(sim.sessions) : qsTr("%1 session").arg(sim.sessions)
                onModified: (v) => sim.sessions = v
            }
        }

        // ---- where the week lands
        ColumnLayout {
            Layout.fillWidth: true
            Layout.alignment: Qt.AlignTop
            Layout.preferredWidth: 420
            spacing: 14

            Repeater {
                model: sim.results
                delegate: ColumnLayout {
                    id: res
                    required property var modelData
                    readonly property color tint: Theme.tone(modelData.tone)
                    Layout.fillWidth: true
                    spacing: 6
                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 10
                        Text {
                            text: sim.shortName(res.modelData.meter)
                            color: Theme.text2
                            font.pixelSize: Theme.fsSmall
                            elide: Text.ElideRight
                            Layout.preferredWidth: 88
                        }
                        Text {
                            text: res.modelData.meter.used_pct_est >= 100 ? qsTr("Déjà à 100\u00a0%")
                                : res.modelData.hit !== null ? sim.hitText(res.modelData.hit)
                                : qsTr("Fin de semaine : %1").arg(Fmt.pct(res.modelData.end))
                            color: res.modelData.tone === "ok" ? Theme.text : res.tint
                            font.pixelSize: Theme.fsH2
                            font.weight: Font.DemiBold
                            horizontalAlignment: Text.AlignRight
                            elide: Text.ElideRight
                            Layout.fillWidth: true
                        }
                    }
                    // used so far, then what the scenario adds, on a 0–100 % track
                    Rectangle {
                        id: track
                        Layout.fillWidth: true
                        Layout.preferredHeight: 8
                        radius: 4
                        color: Theme.surface3
                        readonly property real used: Math.min(100, Math.max(0, res.modelData.meter.used_pct_est || 0))
                        readonly property real end: Math.min(100, Math.max(used, res.modelData.end))
                        Rectangle {
                            width: Math.max(8, parent.width * track.end / 100)
                            height: parent.height
                            radius: 4
                            color: Theme.alpha(res.tint, 0.45)
                            Behavior on width { NumberAnimation { duration: Theme.durFast; easing.type: Easing.OutCubic } }
                        }
                        Rectangle {
                            width: Math.max(track.used > 0 ? 8 : 0, parent.width * track.used / 100)
                            height: parent.height
                            radius: 4
                            color: Theme.dark ? Theme.text2 : Theme.text3
                        }
                        // the target the plan aims at
                        Rectangle {
                            x: parent.width * sim.target / 100 - 1
                            y: -3
                            width: 2
                            height: parent.height + 6
                            radius: 1
                            color: Theme.text3
                        }
                    }
                }
            }

            Text {
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                color: Theme.text2
                font.pixelSize: Theme.fsSmall
                text: {
                    if (!sim.row) return ""
                    let s = qsTr("Soit ≈ %1 de session d'ici le reset").arg(Fmt.hours(sim.sessionHours))
                    if (sim.row.hours_affordable > 0) s += qsTr(" ; le budget restant en paie %1 dans ce mode").arg(Fmt.hours(sim.row.hours_affordable))
                    return s + "."
                }
            }
            Text {
                Layout.fillWidth: true
                wrapMode: Text.WordWrap
                color: Theme.text3
                font.pixelSize: Theme.fsSmall
                text: {
                    const days = sim.primary ? sim.primary.days || [] : []
                    const name = d => d.when === "today" ? qsTr("aujourd'hui") : String(d.label).split(" ")[0]
                    const push = days.filter(d => d.when !== "past" && d.mode === "intense").map(name)
                    const off = days.filter(d => d.when !== "past" && d.mode === "away").map(name)
                    const parts = []
                    if (push.length) parts.push(qsTr("%1 à fond (heures doublées)").arg(sim.join(push)))
                    if (off.length) parts.push(qsTr("%1 (aucune heure)").arg(sim.join(off) + (off.length > 1 ? qsTr(" absents") : qsTr(" absent"))))
                    return (parts.length ? qsTr("Compte %1. ").arg(parts.join(", ")) : "")
                         + qsTr("Ignore ce qui est consommé hors de cette machine.")
                }
            }
        }
    }
}
