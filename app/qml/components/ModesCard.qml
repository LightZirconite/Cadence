pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import Cadence

// "Ce que tu peux te permettre": what each model and effort level costs per session-hour, how
// many session-hours the remaining budget pays in that mode, and whether the user's usual hours
// fit (verdict). The recommended mode is highlighted.
Card {
    id: modesCard
    property var meters: []
    property var modes: ({})
    readonly property var primary: meters.find(m => m.key === "weekly_all") || meters[0] || null
    function shortName(m) { return m.key === "weekly_all" ? "Tous modèles" : String(m.label).replace("Hebdo · ", "") }

    title: "Ce que tu peux te permettre"
    subtitle: expectedH > 0 ? "Tu travailles en général ≈ " + Fmt.hours(expectedH) + " de session d'ici le reset" : "Ce que le budget restant permet, par mode"
    info: "Pour chaque modèle et niveau d'effort : combien de points il coûte par heure de session (mesuré sur tes semaines), et combien d'heures de session le budget restant permet dans ce mode seul, avant que le compteur le plus serré n'atteigne la cible. Le verdict compare cela à ton nombre d'heures habituel d'ici le reset : « Tient » = tu restes sous la cible, « Juste » = à la limite, « Trop » = tu la dépasserais. ≈ = estimé faute d'historique."
    readonly property real expectedH: modesCard.primary && modesCard.primary.pace ? modesCard.primary.pace.expected_session_h_remaining || 0 : 0
    readonly property bool compactTable: width < 470
    readonly property var rows: modesCard.modes.rows || []
    readonly property var meterKeys: modesCard.meters.map(m => m.key)

    EmptyState {
        visible: modesCard.rows.length === 0
        icon: "gauge"
        title: "Pas encore assez d'historique"
        text: modesCard.modes.note || "Les modes apparaîtront après quelques heures d'usage."
    }

    // header row
    RowLayout {
        visible: modesCard.rows.length > 0
        Layout.fillWidth: true
        spacing: 8
        Text { text: "Modèle · effort"; color: Theme.text3; font.pixelSize: Theme.fsMicro; font.weight: Font.Medium; Layout.fillWidth: true }
        Repeater {
            model: modesCard.compactTable ? [] : modesCard.meters
            Text {
                required property var modelData
                text: modesCard.shortName(modelData)
                color: Theme.text3; font.pixelSize: Theme.fsMicro; font.weight: Font.Medium
                horizontalAlignment: Text.AlignRight
                elide: Text.ElideRight
                Layout.preferredWidth: 82
            }
        }
        Text {
            text: modesCard.compactTable ? "Permis" : "Heures permises"
            color: Theme.text3; font.pixelSize: Theme.fsMicro; font.weight: Font.Medium
            horizontalAlignment: Text.AlignRight
            Layout.preferredWidth: modesCard.compactTable ? 50 : 96
            HoverHandler { id: hph }
            Tip { visible: hph.hovered; text: "Heures de session que le budget restant permet dans ce mode, jusqu'à la cible." }
        }
        Item { Layout.preferredWidth: 56 }
    }
    ColumnLayout {
        visible: modesCard.rows.length > 0
        spacing: 2
        Layout.fillWidth: true
        Repeater {
            model: modesCard.rows
            delegate: Rectangle {
                id: mrow
                required property var modelData
                required property int index
                readonly property bool rec: modesCard.modes.recommended === modelData.mode
                readonly property bool cur: modesCard.modes.current === modelData.mode
                Layout.fillWidth: true
                implicitHeight: 36
                radius: 9
                color: rec ? Theme.accentSoft : (mh.hovered ? Theme.alpha(Theme.surface2, 0.8) : "transparent")
                border.width: rec ? 1 : 0
                border.color: Theme.alpha(Theme.accent, 0.45)
                HoverHandler { id: mh }
                RowLayout {
                    anchors.fill: parent
                    anchors.leftMargin: 10
                    anchors.rightMargin: 8
                    spacing: 8
                    FamilyDot { family: mrow.modelData.family }
                    Text {
                        // "Fable · effort élevé" -> "Fable · élevé": the column header says what the parts are.
                        text: String(mrow.modelData.label).replace("effort ", "")
                        color: Theme.text
                        font.pixelSize: Theme.fsBody
                        font.weight: mrow.rec ? Font.DemiBold : Font.Normal
                        elide: Text.ElideRight
                        // natural width, shrinking (with an ellipsis) only when the row is too narrow
                        Layout.preferredWidth: implicitWidth
                        Layout.minimumWidth: 48
                    }
                    Icon {
                        visible: mrow.rec
                        name: "sparkle"; size: 14; color: Theme.accent
                        HoverHandler { id: rech }
                        Tip { visible: rech.hovered; text: "Mode conseillé : le plus capable qui tient jusqu'au reset avec tes heures habituelles." }
                    }
                    Text {
                        visible: mrow.cur
                        text: "actuel"
                        color: Theme.text3
                        font.pixelSize: Theme.fsMicro
                        HoverHandler { id: curh }
                        Tip { visible: curh.hovered; text: "Le mode que tu utilises le plus depuis 24 h." }
                    }
                    Item { Layout.fillWidth: true }
                    Repeater {
                        model: modesCard.compactTable ? [] : modesCard.meterKeys
                        Text {
                            required property var modelData
                            readonly property var r: (mrow.modelData.rates || []).find(x => x.meter === modelData)
                            text: r ? (mrow.modelData.estimated ? "≈ " : "") + Fmt.num(r.pts_per_h, 1) : "—"
                            color: r ? Theme.text2 : Theme.text3
                            font.pixelSize: Theme.fsSmall
                            horizontalAlignment: Text.AlignRight
                            Layout.preferredWidth: 82
                        }
                    }
                    Text {
                        text: Fmt.num(mrow.modelData.hours_affordable, mrow.modelData.hours_affordable < 10 ? 1 : 0) + " h"
                        color: Theme.text
                        font.pixelSize: Theme.fsBody
                        font.weight: Font.Medium
                        horizontalAlignment: Text.AlignRight
                        Layout.preferredWidth: modesCard.compactTable ? 50 : 96
                    }
                    Item {
                        Layout.preferredWidth: 56
                        implicitHeight: 20
                        Chip {
                            anchors.right: parent.right
                            anchors.verticalCenter: parent.verticalCenter
                            implicitHeight: 20
                            text: ({ ok: "Tient", tight: "Juste", no: "Trop" })[mrow.modelData.verdict] || mrow.modelData.verdict
                            tone: ({ ok: "ok", tight: "warn", no: "danger" })[mrow.modelData.verdict] || ""
                        }
                    }
                }
                Tip {
                    visible: mh.hovered
                    text: {
                        const m = mrow.modelData
                        let s = m.label + " : " + (m.rates || []).map(r => Fmt.rate(r.pts_per_h) + " sur " + (modesCard.meters.find(x => x.key === r.meter) || { label: r.meter }).label).join(", ") + ".\n"
                        s += "Le budget restant paie " + Fmt.hours(m.hours_affordable) + " de session dans ce mode"
                             + (modesCard.expectedH > 0 ? " ; tu en fais en général " + Fmt.hours(modesCard.expectedH) + " d'ici le reset" : "") + ".\n"
                        s += "Fin de semaine si tu ne fais que ça : " + (m.projected_final || []).map(p => Fmt.pct(p.pct)).join(" / ") + ".\n"
                        s += "Basé sur " + Fmt.hours(m.basis_session_hours) + " de sessions" + (m.estimated ? " (extrapolé)." : ".")
                        return s
                    }
                }
            }
        }
    }
    Text {
        visible: modesCard.rows.length > 0 && text.length > 0
        text: (modesCard.modes.note || "") + (modesCard.modes.parallelism ? (modesCard.modes.note ? " " : "") + "Parallélisme habituel : " + Fmt.num(modesCard.modes.parallelism, 1) + " sessions." : "")
        color: Theme.text3
        font.pixelSize: Theme.fsSmall
        wrapMode: Text.WordWrap
        Layout.fillWidth: true
    }
    RowLayout {
        visible: !!(modesCard.modes.mix && modesCard.modes.mix.text)
        Layout.fillWidth: true
        Layout.topMargin: 4
        spacing: 10
        Icon { name: "sparkle"; size: 16; color: Theme.accent; Layout.alignment: Qt.AlignTop; Layout.topMargin: 1 }
        Text {
            text: modesCard.modes.mix ? modesCard.modes.mix.text : ""
            color: Theme.text
            font.pixelSize: Theme.fsBody
            font.weight: Font.Medium
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
        }
    }
}
