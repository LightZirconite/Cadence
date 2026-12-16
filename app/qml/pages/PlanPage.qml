pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import Cadence

// "Abonnement": is the plan the right one?
Page {
    id: pg
    readonly property var d: Backend.dashboard
    readonly property var eng: d.engine || ({})
    readonly property var plan: eng.plan || ({})
    readonly property var account: d.account || ({})
    readonly property real usdToEur: Backend.config.usd_to_eur || 0.92
    readonly property string vtone: ({ keep: "ok", downgrade: "opportunity", upgrade: "warn", extra_usage: "warn", insufficient_data: "info" })[plan.verdict] || "info"

    title: qsTr("Abonnement")
    subtitle: account.plan_label ? qsTr("Plan actuel : %1 · %2 par mois").arg(account.plan_label).arg(Fmt.eur(account.price_eur)) : ""

    EmptyState { visible: !Backend.hasData; icon: "plan"; title: Backend.loading ? qsTr("Chargement…") : qsTr("Pas encore de données") }

    Card {
        visible: Backend.hasData
        padding: 24
        tint: Theme.toneSoft(pg.vtone, Theme.dark ? 0.07 : 0.05)
        border.color: Theme.alpha(Theme.tone(pg.vtone), Theme.dark ? 0.3 : 0.28)
        RowLayout {
            spacing: 14
            Layout.fillWidth: true
            Rectangle {
                width: 44; height: 44; radius: 14
                color: Theme.toneSoft(pg.vtone, 0.18)
                Icon { anchors.centerIn: parent; size: 22; name: ({ ok: "checkCircle", opportunity: "trendDown", warn: "trendUp" })[pg.vtone] || "info"; color: Theme.tone(pg.vtone) }
            }
            ColumnLayout {
                spacing: 4
                Layout.fillWidth: true
                Text { text: pg.plan.title || qsTr("Verdict"); color: Theme.text; font.pixelSize: 21; font.weight: Font.DemiBold; wrapMode: Text.WordWrap; Layout.fillWidth: true }
                Flow {
                    spacing: 6
                    Layout.fillWidth: true
                    Chip { text: qsTr("confiance %1").arg(({ low: qsTr("faible"), medium: qsTr("moyenne"), high: qsTr("élevée") })[pg.plan.confidence] || "—"); tone: pg.plan.confidence === "low" ? "warn" : "" }
                    Chip { text: qsTr("%1 semaines analysées").arg(pg.plan.windows_used || 0) }
                    Chip { visible: (pg.plan.capped_windows || 0) > 0; text: pg.plan.capped_windows > 1 ? qsTr("%1 semaines bloquées").arg(pg.plan.capped_windows) : qsTr("%1 semaine bloquée").arg(pg.plan.capped_windows); tone: "warn"; tip: qsTr("Semaines où tu as atteint la limite avant le reset.") }
                }
            }
        }
        Text {
            text: pg.plan.body || ""
            color: Theme.text2
            font.pixelSize: Theme.fsBody + 1
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
            lineHeight: 1.2
        }
    }

    GridLayout {
        visible: Backend.hasData && (pg.plan.by_plan || []).length > 0
        columns: pg.wide ? Math.max(1, (pg.plan.by_plan || []).length) : 1
        columnSpacing: Theme.gap
        rowSpacing: Theme.gap
        Layout.fillWidth: true
        Repeater {
            model: pg.plan.by_plan || []
            delegate: Card {
                id: pc
                required property var modelData
                readonly property var p: modelData
                readonly property bool target: pg.plan.target_plan === p.plan
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.preferredWidth: 300
                padding: 20
                border.color: p.is_current ? Theme.alpha(Theme.accent, 0.6) : (target ? Theme.alpha(Theme.opportunity, 0.6) : Theme.border)
                RowLayout {
                    Layout.fillWidth: true
                    Layout.preferredHeight: 26   // same header height with or without a chip
                    Text { text: pc.p.label; color: Theme.text; font.pixelSize: 18; font.weight: Font.DemiBold; Layout.fillWidth: true }
                    Chip { visible: pc.p.is_current; text: qsTr("ton plan"); tone: "info" }
                    Chip { visible: pc.target && !pc.p.is_current; text: qsTr("suggéré"); tone: "opportunity" }
                }
                Row {
                    spacing: 4
                    Text { text: Fmt.eur(pc.p.price_eur); color: Theme.text; font.pixelSize: 26; font.weight: Font.DemiBold; font.letterSpacing: -0.4 }
                    Text { text: qsTr("/ mois"); color: Theme.text3; font.pixelSize: Theme.fsBody; anchors.baseline: parent.children[0].baseline }
                }
                Text {
                    text: pc.p.is_current ? qsTr("Référence") : (pc.p.monthly_delta_eur < 0 ? qsTr("Économie de %1 par mois").arg(Fmt.eur(-pc.p.monthly_delta_eur)) : qsTr("Surcoût de %1 par mois").arg(Fmt.eur(pc.p.monthly_delta_eur)))
                    color: pc.p.monthly_delta_eur < 0 ? Theme.ok : (pc.p.is_current ? Theme.text3 : Theme.text2)
                    font.pixelSize: Theme.fsSmall
                    font.weight: Font.Medium
                }
                Rectangle { Layout.fillWidth: true; height: 1; color: Theme.border }
                Repeater {
                    model: [
                        { k: qsTr("Capacité"), v: qsTr("%1 de ton plan").arg(Fmt.factor(pc.p.capacity_ratio)), t: qsTr("Quota hebdomadaire comparé à ton plan actuel.") },
                        { k: qsTr("Semaine moyenne"), v: pc.p.mean_pct > 100 ? (pc.p.is_current ? qsTr("\u2248 100 % (limite)") : qsTr("bloqué")) : Fmt.pct(pc.p.mean_pct), t: qsTr("Où tes semaines passées auraient fini sur ce forfait (« bloqué » : la limite aurait été atteinte avant le reset).") },
                        { k: qsTr("Semaine chargée (9 sur 10)"), v: pc.p.p90_pct > 100 ? (pc.p.is_current ? qsTr("100 % (limite)") : qsTr("bloqué")) : Fmt.pct(pc.p.p90_pct), t: qsTr("9 semaines sur 10 finissent en dessous.") },
                        { k: qsTr("Semaines bloquées"), v: pc.p.blocked_windows + " / " + pc.p.windows, t: qsTr("Semaines où tu aurais atteint la limite avant le reset.") },
                        { k: qsTr("Blocage typique"), v: pc.p.typical_block || qsTr("jamais"), t: qsTr("Moment habituel où la limite aurait été atteinte.") }
                    ]
                    delegate: RowLayout {
                        required property var modelData
                        Layout.fillWidth: true
                        spacing: 8
                        Text { text: parent.modelData.k; color: Theme.text2; font.pixelSize: Theme.fsSmall; Layout.fillWidth: true; elide: Text.ElideRight }
                        Text { text: parent.modelData.v; color: Theme.text; font.pixelSize: Theme.fsSmall; font.weight: Font.Medium }
                        HoverHandler { id: rh }
                        Tip { visible: rh.hovered; text: parent.modelData.t }
                    }
                }
                Item { Layout.fillHeight: true }
                // The current plan is judged by its own record (it can be the largest one and still
                // hit the limit some weeks); the others by whether they would suit this usage.
                Chip {
                    text: pc.p.is_current
                          ? (pc.p.fits ? qsTr("te convient") : qsTr("limite atteinte %1 sem. sur %2").arg(pc.p.blocked_windows).arg(pc.p.windows))
                          : (pc.p.fits ? qsTr("te conviendrait") : qsTr("trop juste pour toi"))
                    tone: pc.p.fits ? "ok" : (pc.p.is_current ? "warn" : "danger")
                    icon: pc.p.fits ? "check" : (pc.p.is_current ? "alert" : "x")
                }
            }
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
            title: qsTr("Ce que vaut ton usage")
            subtitle: qsTr("30 derniers jours, au tarif public de l'API")
            info: qsTr("Valeur des jetons de cette machine au tarif de l'API, comparée au prix de l'abonnement. L'usage hors de cette machine n'est pas compté : la vraie valeur est plus haute.")
            RowLayout {
                spacing: 18
                Layout.fillWidth: true
                ColumnLayout {
                    spacing: 2
                    Text { text: Fmt.eur((pg.plan.value_usd_30d || 0) * pg.usdToEur); color: Theme.text; font.pixelSize: 28; font.weight: Font.DemiBold }
                    Text { text: qsTr("valeur API (%1)").arg(Fmt.usd(pg.plan.value_usd_30d)); color: Theme.text3; font.pixelSize: Theme.fsSmall }
                }
                ColumnLayout {
                    spacing: 2
                    Text { text: Fmt.factor(pg.plan.roi); color: (pg.plan.roi || 0) >= 1 ? Theme.ok : Theme.warn; font.pixelSize: 28; font.weight: Font.DemiBold }
                    Text { text: qsTr("le prix de l'abonnement"); color: Theme.text3; font.pixelSize: Theme.fsSmall }
                }
            }
            Rectangle {
                Layout.fillWidth: true
                height: 10; radius: 5
                color: Theme.surface2
                Rectangle {
                    height: parent.height; radius: 5
                    width: parent.width * Math.min(1, 1 / Math.max(1, pg.plan.roi || 1))
                    color: Theme.text3
                }
                Rectangle {
                    visible: (pg.plan.roi || 0) > 1
                    x: parent.width * Math.min(1, 1 / Math.max(1, pg.plan.roi || 1)) + 2
                    width: Math.max(0, parent.width - x)
                    height: parent.height; radius: 5
                    color: Theme.ok
                }
            }
            Text {
                text: qsTr("Gris : le prix (%1). Vert : ce que tu en tires en plus.").arg(Fmt.eur(pg.account.price_eur))
                color: Theme.text3; font.pixelSize: Theme.fsSmall; wrapMode: Text.WordWrap; Layout.fillWidth: true
            }
            Rectangle { Layout.fillWidth: true; height: 1; color: Theme.border }
            Repeater {
                model: [
                    { k: qsTr("Inutilisé par mois"), v: Fmt.eur(pg.plan.unused_eur_per_month), t: qsTr("Part moyenne du quota laissée au reset (%1), convertie en euros d'abonnement.").arg(Fmt.pct(pg.plan.mean_unused_pct)) },
                    { k: qsTr("Taux de change"), v: pg.plan.usd_per_point ? qsTr("≈ %1 par point").arg(Fmt.usd(pg.plan.usd_per_point)) : qsTr("pas encore appris"), t: qsTr("Valeur API d'un point du compteur hebdo (1 % de la semaine), apprise en comparant tes jetons au compteur.") },
                    { k: qsTr("Quota d'une semaine"), v: pg.plan.weekly_allowance_usd ? "≈ " + Fmt.usd(pg.plan.weekly_allowance_usd) : "—", t: qsTr("Valeur API de 100 % du compteur hebdo.") },
                    { k: qsTr("Semaine médiane"), v: Fmt.pct(pg.plan.median_final_pct), t: qsTr("La moitié de tes semaines finit en dessous.") },
                    { k: qsTr("Semaine la plus chargée"), v: Fmt.pct(pg.plan.max_final_pct), t: "" }
                ]
                delegate: RowLayout {
                    required property var modelData
                    Layout.fillWidth: true
                    spacing: 8
                    Text { text: parent.modelData.k; color: Theme.text2; font.pixelSize: Theme.fsSmall; Layout.fillWidth: true }
                    Text { text: parent.modelData.v; color: Theme.text; font.pixelSize: Theme.fsSmall; font.weight: Font.Medium }
                    HoverHandler { id: vh }
                    Tip { visible: vh.hovered && parent.modelData.t.length > 0; text: parent.modelData.t }
                }
            }
        }

        Card {
            Layout.fillWidth: true; Layout.fillHeight: true; Layout.alignment: Qt.AlignTop
            title: qsTr("Selon le type de semaine")
            subtitle: qsTr("Fin de semaine moyenne et maximale")
            info: qsTr("Les semaines de cours et les vacances ne se ressemblent pas : le verdict en tient compte.")
            EmptyState { visible: (pg.plan.by_regime || []).length === 0; icon: "calendar"; text: qsTr("Pas encore assez de semaines de chaque type.") }
            Repeater {
                model: pg.plan.by_regime || []
                delegate: ColumnLayout {
                    id: rg
                    required property var modelData
                    spacing: 6
                    Layout.fillWidth: true
                    RowLayout {
                        Layout.fillWidth: true
                        Text { text: rg.modelData.label; color: Theme.text; font.pixelSize: Theme.fsBody; font.weight: Font.Medium; Layout.fillWidth: true }
                        Text { text: qsTr("%1 sem.").arg(rg.modelData.windows); color: Theme.text3; font.pixelSize: Theme.fsSmall }
                    }
                    Item {
                        Layout.fillWidth: true
                        implicitHeight: 22
                        Rectangle { anchors.verticalCenter: parent.verticalCenter; width: parent.width; height: 8; radius: 4; color: Theme.surface2 }
                        Rectangle {
                            anchors.verticalCenter: parent.verticalCenter
                            width: parent.width * Math.min(1, rg.modelData.max_final_pct / 110); height: 8; radius: 4
                            color: Theme.alpha(Theme.accent, 0.3)
                        }
                        Rectangle {
                            anchors.verticalCenter: parent.verticalCenter
                            width: parent.width * Math.min(1, rg.modelData.mean_final_pct / 110); height: 8; radius: 4
                            color: Theme.accent
                        }
                        Rectangle { x: parent.width * 100 / 110; width: 2; height: parent.height; color: Theme.danger; opacity: 0.7 }
                    }
                    Text {
                        text: qsTr("moyenne %1 · maximum %2").arg(Fmt.pct(rg.modelData.mean_final_pct)).arg(Fmt.pct(rg.modelData.max_final_pct))
                        color: Theme.text2; font.pixelSize: Theme.fsSmall
                    }
                }
            }
            Legend {
                visible: (pg.plan.by_regime || []).length > 0
                items: [{ label: qsTr("Moyenne"), color: Theme.accent }, { label: qsTr("Maximum"), color: Theme.alpha(Theme.accent, 0.3) }, { label: qsTr("Limite"), color: Theme.danger, line: true }]
            }
        }
    }
    Item { implicitHeight: 4 }
}
