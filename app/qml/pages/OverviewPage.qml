pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import Cadence
import "../components/charts.js" as C

// "Aujourd'hui": where the week ends, speed up or slow down, what can be afforded.
Page {
    id: pg
    readonly property var d: Backend.dashboard
    readonly property var eng: d.engine || ({})
    readonly property var meters: eng.meters || []
    readonly property var primary: meters.find(m => m.key === "weekly_all") || meters[0] || null
    readonly property var others: meters.filter(m => !primary || m.key !== primary.key)
    readonly property var advice: eng.advice || ({})
    // The advice may be about another meter than the one the tiles and the plan show (Fable).
    readonly property var adviceOther: meters.find(m => m.key === advice.meter && (!primary || m.key !== primary.key)) || null
    readonly property var modes: eng.modes || ({})
    readonly property var live: d.live || ({})
    readonly property var today: d.today || ({})
    readonly property var collector: d.collector || ({})
    readonly property bool importing: (collector.initial_import || {}).done === false
    // Limit resets: those the user holds (declared in the settings) and those used this week
    // (seen on the meters). Identical held resets are shown once, with their count.
    readonly property var held: (eng.resets || {}).grants || []
    readonly property var heldGroups: {
        const out = []
        for (const g of held) {
            const same = out.find(o => o.label === g.label && o.advice === g.advice)
            if (same) same.count += 1
            else out.push({ label: g.label, summary: g.summary, advice: g.advice, action: g.action, count: 1 })
        }
        return out
    }
    readonly property var usedResets: {
        const out = []
        for (const m of meters)
            for (const r of (m.resets || []))
                out.push({ meter: shortName(m), ts: r.ts, from: r.from_pct, to: r.to_pct, back: r.given_back_pts, scoped: r.kind === "scoped_reset", plan: r.kind === "plan_change" })
        return out.sort((a, b) => a.ts - b.ts)
    }
    property string chartMeter: "weekly_all"
    // "today": where the week stands. "plan": the tools to choose a model, an effort and a rhythm
    // before starting work (the modes table and the simulator), kept off the first view so that
    // it still reads in three seconds.
    property string tab: Backend.initialTab === "plan" ? "plan" : "today"
    readonly property var chartM: meters.find(m => m.key === chartMeter) || primary

    function hasForecast(m) { return !!m && !!m.forecast && m.forecast.method !== "none" }
    function meterTone(m) {
        if (!m) return "info"
        if (advice.meter === m.key && advice.tone) return advice.tone
        const f = m.forecast || {}
        if (C.blocks(f)) return "danger"
        if (!hasForecast(m)) return m.used_pct_est >= 99.5 ? "danger" : "info"
        if (C.outcome(f) === "may_block") return "warn"
        if (f.waste_pts_p50 >= 15) return "opportunity"
        return "ok"
    }
    // Projected demand >= 100: lead with the moment the limit is reached, then the demand itself.
    function overshoot(m) { return hasForecast(m) && m.forecast.p50 >= 100 }
    function demandText(v) { return v > 200 ? qsTr("plus de 200\u202f%") : "\u2248\u00a0" + Fmt.pct(v) }
    // The meter stops at 100: a range past it reads "plus de 100 %", never "48–1 905".
    function rangeText(f) {
        if (!f) return ""
        if (f.p10 >= 100) return qsTr("100\u00a0% dans presque tous les cas")
        if (f.p90 > 100) return qsTr("de %1 à plus de 100\u202f%").arg(Fmt.pct(f.p10))
        return qsTr("de %1 à %2").arg(Fmt.pct(f.p10)).arg(Fmt.pct(f.p90))
    }
    function forecastLine(m) {
        if (!hasForecast(m)) return importing ? qsTr("prévision après l'import") : qsTr("pas encore de prévision")
        const f = m.forecast
        if (overshoot(m)) {
            return f.hit_ts_p50 ? qsTr("100\u00a0% atteint %1 vers %2").arg(Fmt.day(f.hit_ts_p50)).arg(Fmt.time(f.hit_ts_p50))
                                : qsTr("100\u00a0% atteint avant le reset")
        }
        return qsTr("prévision %1 (%2–%3)").arg(Fmt.pct(f.p50)).arg(Fmt.num(f.p10)).arg(Fmt.num(f.p90))
    }
    function forecastNote(m) {
        return overshoot(m) ? qsTr("demande projetée %1").arg(demandText(m.forecast.p50)) : ""
    }
    function shortName(m) { return m.key === "weekly_all" ? qsTr("Tous modèles") : m.label.replace(/^(Hebdo|Weekly) · /, "") }

    title: qsTr("Aujourd'hui")
    subtitle: primary ? qsTr("Semaine du %1, reset %2").arg(Fmt.range(primary.window_start, primary.window_end).replace(/\s*–\s*/, qsTr(" au "))).arg(Fmt.dateTime(primary.window_end)) : ""
    headerRight: [
        Chip {
            // the rail already shows it when it has room for labels
            visible: Backend.hasData && pg.Window.width < 900
            dotColor: Theme.tone(FreshState.tone)
            text: FreshState.label
            tip: FreshState.explanation
        },
        Chip {
            visible: !!pg.primary
            icon: "clock"
            text: pg.primary ? qsTr("Reset %1").arg(Fmt.relative(pg.primary.window_end, Backend.now)) : ""
            tip: pg.primary ? qsTr("Le compteur repart de zéro %1.").arg(Fmt.dateTime(pg.primary.window_end)) : ""
        },
        Chip {
            visible: pg.held.length > 0
            icon: "refresh"
            // the count only: what to do with them is in the advice (when one is pressing) and
            // under the gauge (when there is nothing to do yet)
            readonly property bool urgent: pg.held.some(g => g.action === "now" || g.action === "soon")
            text: pg.held.length > 1 ? qsTr("%1 resets en réserve").arg(pg.held.length) : qsTr("%1 reset en réserve").arg(pg.held.length)
            tone: urgent ? "opportunity" : ""
            tip: pg.heldGroups.map(g => qsTr("%1 : %2").arg(g.label + (g.count > 1 ? " ×" + g.count : "")).arg(g.advice)).join("\n\n")
                 + "\n\n" + qsTr("À déclencher dans Claude : Réglages > Utilisation.")
        },
        Chip {
            visible: !!(pg.eng.regime && pg.eng.regime.label)
            text: pg.eng.regime ? pg.eng.regime.label : ""
            tone: pg.eng.regime && pg.eng.regime.current === "free" ? "opportunity" : ""
            tip: {
                const r = pg.eng.regime || {}
                const basis = { calendar: qsTr("d'après ton calendrier"), detected: qsTr("détecté d'après ton rythme"),
                                prior: qsTr("par défaut, en attendant des données"), single: qsTr("un seul régime connu") }[r.basis] || ""
                return qsTr("Type de semaine %1. Les prévisions comparent cette semaine aux semaines du même type.").arg(basis)
            }
        }
    ]

    // ---------------------------------------------------------------- loading skeleton
    GridLayout {
        visible: !Backend.hasData && Backend.loading
        columns: pg.wide ? 2 : 1
        columnSpacing: Theme.gap
        rowSpacing: Theme.gap
        Layout.fillWidth: true
        Repeater {
            model: pg.wide ? 4 : 3
            Card {
                Layout.fillWidth: true
                Layout.preferredHeight: 230
                Skeleton { Layout.preferredWidth: 140; Layout.fillWidth: false }
                Skeleton { implicitHeight: 90 }
                Skeleton { Layout.preferredWidth: 220; Layout.fillWidth: false }
                Item { Layout.fillHeight: true }
            }
        }
    }
    EmptyState {
        visible: !Backend.hasData && !Backend.loading
        Layout.topMargin: 56
        icon: "database"
        title: qsTr("Pas encore de données")
        text: Backend.cldAvailable ? qsTr("Le collecteur n'a encore rien écrit. Lance « cld daemon » ou attends le premier cycle.")
                                   : qsTr("Installe Cadence (programme « cld ») pour commencer le suivi.")
    }

    Segmented {
        visible: Backend.hasData
        model: [{ value: "today", label: qsTr("Vue d'ensemble") }, { value: "plan", label: qsTr("Planifier") }]
        current: pg.tab
        onPicked: (v) => pg.tab = v
    }

    // ---------------------------------------------------------------- verdict
    // One glance: the meter and what to do about it. Then three plain answers, in this order:
    // where the week lands, the risk of being blocked, what can be spent today. Everything else
    // (ranges, pace, rates) lives in the tooltips.
    Card {
        id: hero
        visible: Backend.hasData && pg.tab === "today"
        padding: pg.medium ? 26 : 20
        spacing: 18
        readonly property string tone: pg.advice.tone || "info"
        tint: Theme.toneSoft(tone, Theme.dark ? 0.055 : 0.04)
        border.color: Theme.alpha(Theme.tone(tone), Theme.dark ? 0.24 : 0.22)
        readonly property bool stack: width < 600
        readonly property real gaugeSize: Math.min(stack ? 220 : 232, width - 44)
        readonly property var m: pg.primary
        readonly property var f: m && m.forecast ? m.forecast : ({})
        readonly property var pace: m && m.pace ? m.pace : ({})
        readonly property bool fc: pg.hasForecast(m)
        readonly property real spent: pace.today_spent_pts || 0
        readonly property real todayLeft: pace.today_budget_pts || 0
        readonly property real planned: pace.today_planned_pts > 0 ? pace.today_planned_pts : spent + todayLeft

        GridLayout {
            columns: hero.stack ? 1 : 2
            columnSpacing: 36
            rowSpacing: 18
            Layout.fillWidth: true

            ColumnLayout {
                spacing: 2
                Layout.alignment: Qt.AlignHCenter | Qt.AlignVCenter
                Gauge {
                    Layout.alignment: Qt.AlignHCenter
                    Layout.preferredWidth: hero.gaugeSize
                    Layout.preferredHeight: hero.gaugeSize * 0.9
                    value: hero.m ? hero.m.used_pct_est : 0
                    ideal: hero.pace.ideal_now_pct !== undefined ? hero.pace.ideal_now_pct : null
                    toneColor: Theme.tone(pg.meterTone(hero.m))
                    thickness: hero.gaugeSize * 0.07
                    subText: qsTr("utilisés cette semaine")
                    centerSize: hero.gaugeSize * 0.22
                    muted: !!(hero.m && hero.m.stale)
                    HoverHandler { id: gh }
                    Tip {
                        visible: gh.hovered
                        text: qsTr("Ton compteur hebdo (tous modèles), tel que Claude l'affiche : 100 % = bloqué jusqu'au reset.\nLe petit trait marque où tu devrais être maintenant pour finir la semaine à %1 en suivant tes heures habituelles.")
                              .arg(Fmt.pct(hero.pace.target_pct || 97))
                    }
                }
                Text {
                    Layout.alignment: Qt.AlignHCenter
                    text: hero.m ? qsTr("Reset %1").arg(Fmt.dateTime(hero.m.window_end)) : ""
                    color: Theme.text3
                    font.pixelSize: Theme.fsSmall
                }
                Chip {
                    Layout.alignment: Qt.AlignHCenter
                    Layout.topMargin: 6
                    visible: !!(hero.m && hero.m.stale)
                    text: qsTr("mesure ancienne")
                    tone: "warn"
                    tip: qsTr("La dernière mesure date de %1.").arg(hero.m ? Fmt.dateTime(hero.m.last_sample_ts) : "")
                }
            }

            // the verdict: a tone, one sentence, what to do
            ColumnLayout {
                spacing: 12
                Layout.fillWidth: true
                Layout.alignment: Qt.AlignVCenter

                Rectangle {
                    implicitHeight: 28
                    implicitWidth: toneRow.implicitWidth + 22
                    radius: 14
                    color: Theme.toneSoft(hero.tone, Theme.dark ? 0.16 : 0.12)
                    Row {
                        id: toneRow
                        anchors.centerIn: parent
                        spacing: 7
                        Icon {
                            anchors.verticalCenter: parent.verticalCenter
                            size: 15
                            stroke: 2
                            color: Theme.tone(hero.tone)
                            name: ({ ok: "checkCircle", warn: "alert", danger: "alert", opportunity: "trendUp" })[pg.advice.tone] || "info"
                        }
                        Text {
                            anchors.verticalCenter: parent.verticalCenter
                            text: (({ ok: qsTr("Tout va bien"), warn: qsTr("À surveiller"), danger: qsTr("Ralentis"), opportunity: qsTr("Tu as de la marge"), info: qsTr("Information") })[pg.advice.tone] || qsTr("Conseil"))
                                  + (pg.adviceOther ? " · " + pg.shortName(pg.adviceOther) : "")
                            color: Theme.tone(hero.tone)
                            font.pixelSize: Theme.fsMicro + 0.5
                            font.weight: Font.Bold
                            font.capitalization: Font.AllUppercase
                            font.letterSpacing: 0.7
                        }
                    }
                }
                Text {
                    text: pg.advice.title || ""
                    color: Theme.text
                    font.pixelSize: hero.stack ? 24 : 30
                    font.weight: Font.Bold
                    font.letterSpacing: -0.8
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                    lineHeight: 1.05
                }
                Text {
                    visible: text.length > 0
                    text: pg.advice.body || ""
                    color: Theme.text2
                    font.pixelSize: Theme.fsBody + 1.5
                    wrapMode: Text.WordWrap
                    Layout.fillWidth: true
                    lineHeight: 1.25
                }
                    // import progress (first run)
                    ColumnLayout {
                        visible: pg.importing
                        spacing: 6
                        Layout.fillWidth: true
                        readonly property var imp: pg.collector.initial_import || ({})
                        Rectangle {
                            Layout.fillWidth: true
                            height: 8; radius: 4
                            color: Theme.alpha(Theme.info, 0.16)
                            Rectangle {
                                height: parent.height; radius: 4
                                width: parent.width * (parent.parent.imp.files_total > 0 ? parent.parent.imp.files_done / parent.parent.imp.files_total : 0)
                                color: Theme.info
                            }
                        }
                        Text {
                            text: qsTr("%1 fichiers lus sur %2 · %3 requêtes déjà comptées").arg(Fmt.num(parent.imp.files_done))
                                  .arg(Fmt.num(parent.imp.files_total)).arg(Fmt.num(pg.collector.events_total))
                            color: Theme.text3
                            font.pixelSize: Theme.fsSmall
                            Layout.fillWidth: true
                            wrapMode: Text.WordWrap
                        }
                    }
                Flow {
                    visible: (pg.advice.actions || []).some(a => a && a.length > 0)
                    Layout.fillWidth: true
                    Layout.topMargin: 2
                    spacing: 8
                    Repeater {
                        model: (pg.advice.actions || []).filter(a => a && a.length > 0).slice(0, 3)
                        delegate: Rectangle {
                            id: act
                            required property var modelData
                            implicitHeight: actText.implicitHeight + 16
                            implicitWidth: Math.min(actText.implicitWidth + 44, parent.width)
                            radius: 12
                            color: Theme.dark ? Theme.alpha(Theme.surface2, 0.85) : Theme.surface
                            border.width: 1
                            border.color: Theme.border
                            Icon {
                                x: 12
                                anchors.verticalCenter: parent.verticalCenter
                                name: "chevronRight"; size: 15; stroke: 2
                                color: Theme.tone(hero.tone)
                            }
                            Text {
                                id: actText
                                x: 32
                                width: act.width - 44
                                anchors.verticalCenter: parent.verticalCenter
                                text: act.modelData
                                color: Theme.text
                                font.pixelSize: Theme.fsBody
                                font.weight: Font.Medium
                                wrapMode: Text.WordWrap
                            }
                        }
                    }
                }
            }
        }

        // the other meters (Fable) and the limit resets, one quiet line each
        Rectangle {
            visible: secondary.visibleChildren.length > 0
            Layout.fillWidth: true
            height: 1
            color: Theme.border
        }
        ColumnLayout {
            id: secondary
            spacing: 8
            Layout.fillWidth: true
            // secondary meters (Fable): one quiet line each
            Repeater {
                model: pg.others
                delegate: RowLayout {
                    id: om
                    required property var modelData
                    spacing: 8
                    Layout.fillWidth: true
                    FamilyDot { family: "fable" }
                    Text {
                        Layout.fillWidth: true
                        wrapMode: Text.WordWrap
                        color: Theme.text2
                        font.pixelSize: Theme.fsSmall
                        text: {
                            const m = om.modelData
                            const name = pg.shortName(m)
                            if (m.estimated)
                                return qsTr("%1 : compteur non mesuré par Cadence").arg(name)
                                       + (pg.hasForecast(m) ? qsTr(" (estimation ≈ %1 en fin de semaine, peu fiable)").arg(m.forecast.p50 > 150 ? qsTr("plus de 150 %") : Fmt.pct(m.forecast.p50)) : "")
                            return qsTr("%1 : %2 utilisés").arg(name).arg(Fmt.pct(m.used_pct_est))
                                   + (pg.hasForecast(m) ? qsTr(", fin prévue ≈ %1, risque d'être bloqué %2").arg(m.forecast.p50 >= 100 && C.blocks(m.forecast) ? qsTr("%1 (bloqué)").arg(Fmt.pct(100)) : Fmt.pct(Math.min(m.forecast.p50, 100))).arg(Fmt.pct(Math.round(C.blockRisk(m.forecast) * 100))) : "")
                        }
                    }
                    HoverHandler { id: omh }
                    Tip {
                        visible: omh.hovered
                        text: om.modelData.estimated
                              ? qsTr("Claude a un compteur séparé pour Fable, mais Cadence ne le reçoit pas en ce moment. Le chiffre ne compte que l'usage vu sur cette machine : c'est un minimum, pas une mesure. La vraie valeur est dans Claude (Réglages > Utilisation) ; la page Réglages de Cadence dit pourquoi le compteur manque.")
                              : qsTr("Compteur séparé pour Fable : Fable compte deux fois plus vite sur ce compteur que sur le compteur tous modèles.")
                    }
                }
            }
            // limit resets used this week: the meter restarted, the week's usage did not
            Repeater {
                model: pg.usedResets
                delegate: RowLayout {
                    id: ur
                    required property var modelData
                    spacing: 8
                    Layout.fillWidth: true
                    Icon { name: "refresh"; size: 13; stroke: 1.8; color: Theme.opportunity }
                    Text {
                        Layout.fillWidth: true
                        wrapMode: Text.WordWrap
                        color: Theme.text
                        font.pixelSize: Theme.fsSmall
                        text: (ur.modelData.plan ? qsTr("Nouvel abonnement %1 · %2 : %3 → %4") : qsTr("Reset utilisé %1 · %2 : %3 → %4")).arg(Fmt.dateTime(ur.modelData.ts)).arg(ur.modelData.meter)
                              .arg(Fmt.pct(ur.modelData.from)).arg(Fmt.pct(ur.modelData.to))
                    }
                    HoverHandler { id: urh }
                    Tip {
                        visible: urh.hovered
                        text: (ur.modelData.scoped
                               ? qsTr("Un reset de modèle ne rend que la part dépensée sur ce modèle : %1 rendus, le reste était déjà consommé.").arg(Fmt.pts(ur.modelData.back))
                               : qsTr("Le compteur est reparti de zéro : %1 rendus.").arg(Fmt.pts(ur.modelData.back)))
                              + "\n" + qsTr("Le reset de la semaine ne bouge pas, et le budget des jours restants repart de la nouvelle valeur.")
                    }
                }
            }
            // limit resets held with nothing to do yet (a pressing one is in the advice)
            Repeater {
                model: pg.heldGroups.filter(g => g.action === "hold")
                delegate: RowLayout {
                    id: hg
                    required property var modelData
                    spacing: 8
                    Layout.fillWidth: true
                    Icon { name: "refresh"; size: 13; stroke: 1.8; color: Theme.text3 }
                    Text {
                        Layout.fillWidth: true
                        wrapMode: Text.WordWrap
                        color: Theme.text2
                        font.pixelSize: Theme.fsSmall
                        text: qsTr("%1 en réserve : %2").arg(hg.modelData.label + (hg.modelData.count > 1 ? " ×" + hg.modelData.count : "")).arg(hg.modelData.summary)
                    }
                    HoverHandler { id: hgh }
                    Tip { visible: hgh.hovered; text: hg.modelData.advice + "\n\n" + qsTr("À déclencher dans Claude : Réglages > Utilisation.") }
                }
            }
        }
    }

    // ---------------------------------------------------------------- three answers
    GridLayout {
        visible: Backend.hasData && pg.tab === "today"
        columns: pg.medium ? 3 : 1
        columnSpacing: Theme.gap
        rowSpacing: Theme.gap
        Layout.fillWidth: true

        // 1. where the week lands
        Card {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.preferredWidth: 100
            Answer {
                icon: "calendar"
                // 100 % right before the reset is a week used in full; only earlier is it a block
                readonly property bool blocked: hero.fc && C.blocks(hero.f) && hero.f.p50 >= 100
                tone: !hero.fc ? "info" : (blocked ? "danger" : "ok")
                label: qsTr("Fin de semaine prévue")
                value: !hero.fc ? "—"
                     : blocked ? qsTr("bloqué") : "≈ " + Fmt.pct(Math.min(hero.f.p50, 100))
                valueColor: blocked ? Theme.danger : Theme.text
                detail: !hero.fc ? (pg.importing ? qsTr("Prévision après l'import de l'historique") : qsTr("Pas encore assez de mesures"))
                      : C.outcome(hero.f) === "full"
                        ? (hero.f.hit_ts_p50 ? qsTr("100\u00a0% vers %1, juste avant le reset : tout est utilisé").arg(Fmt.time(hero.f.hit_ts_p50))
                                             : qsTr("Tout ton quota est utilisé juste avant le reset"))
                      : blocked
                        ? (hero.f.hit_ts_p50 ? qsTr("Limite probablement atteinte %1").arg(Fmt.dateTime(hero.f.hit_ts_p50)) : qsTr("Limite probablement atteinte avant le reset"))
                          + qsTr(" · à ton rythme il faudrait %1").arg(pg.demandText(hero.f.p50))
                      : qsTr("Fourchette probable : %1").arg(pg.rangeText(hero.f))
                help: qsTr("Où ton compteur devrait être au reset si tu gardes ton rythme habituel. Cadence compare cette semaine à tes semaines passées, et tient compte du fait que tu ralentis quand le compteur est haut. La fourchette couvre 8 chances sur 10.")
            }
        }
        // 2. risk of being blocked
        Card {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.preferredWidth: 100
            Answer {
                readonly property real p: C.blockRisk(hero.f)
                readonly property string outcome: C.outcome(hero.f)
                icon: "alert"
                tone: !hero.fc ? "info" : (C.blocks(hero.f) ? "danger" : (outcome === "may_block" ? "warn" : "ok"))
                label: qsTr("Risque d'être bloqué avant le reset")
                value: hero.fc ? Fmt.pct(Math.round(p * 100)) : "—"
                valueColor: !hero.fc ? Theme.text : Theme.tone(tone)
                detail: !hero.fc ? (pg.importing ? qsTr("Prévision après l'import de l'historique") : qsTr("Pas encore assez de mesures"))
                      : outcome === "full" ? qsTr("100\u00a0% seulement à la toute fin : rien n'est perdu")
                      : p >= 0.5 && hero.f.hit_ts_p50 ? qsTr("Au rythme habituel, 100 % %1").arg(Fmt.dateTime(hero.f.hit_ts_p50))
                      : p >= 0.2 ? qsTr("Possible si la semaine ressemble à tes semaines chargées")
                      : qsTr("Peu probable à ton rythme habituel")
                help: qsTr("Part des scénarios simulés (tirés de tes semaines passées) où le compteur touche 100 % plus de 2 h avant le reset. L'atteindre dans les 2 dernières heures ne compte pas : ton quota est simplement utilisé en entier.")
            }
        }
        // 3. today's budget
        Card {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.preferredWidth: 100
            Answer {
                icon: "bolt"
                tone: hero.spent > hero.planned + 0.05 ? "warn" : "info"
                label: qsTr("À dépenser encore aujourd'hui")
                value: (hero.todayLeft >= 2 ? qsTr("%1 pts") : qsTr("%1 pt")).arg(Fmt.num(hero.todayLeft, hero.todayLeft < 10 ? 1 : 0))
                valueColor: hero.spent > hero.planned + 0.05 ? Theme.warn : Theme.text
                progress: hero.planned > 0 ? Math.min(1, hero.spent / hero.planned) : null
                detail: (hero.spent >= 2 ? qsTr("%1 dépensés sur %2 prévus aujourd'hui") : qsTr("%1 dépensé sur %2 prévus aujourd'hui")).arg(Fmt.num(hero.spent, 1)).arg(Fmt.num(hero.planned, 1))
                        + (hero.pace.max_pts_per_day > 0 && !(hero.pace.days_remaining < 1) ? qsTr(" · au plus %1 pts par jour jusqu'au reset").arg(Fmt.num(hero.pace.max_pts_per_day, 0)) : "")
                help: qsTr("1 point = 1 % de ton quota de la semaine. Le budget du jour répartit ce qui reste jusqu'à la cible (%1) selon tes heures habituelles. Ce n'est pas un mur : dépasser aujourd'hui baisse les jours suivants, rester en dessous les monte.")
                      .arg(Fmt.pct(hero.pace.target_pct || 97))
            }
        }
    }

    // ---------------------------------------------------------------- day plan
    DayPlanCard {
        visible: Backend.hasData && pg.tab === "today" && !!pg.primary && (pg.primary.days || []).length > 0
        meter: pg.primary
    }

    // ---------------------------------------------------------------- week chart
    Card {
        visible: Backend.hasData && pg.tab === "today" && !!pg.chartM
        title: qsTr("Ta semaine")
        subtitle: pg.chartM ? pg.chartM.label + " · " + Fmt.range(pg.chartM.window_start, pg.chartM.window_end) : ""
        info: qsTr("Ligne pleine : ton compteur, mesuré par Claude (sessions dans le cloud comprises). Ligne pointillée : où il devrait aller si tu gardes ton rythme habituel. Bande claire : là où la semaine finira 8 fois sur 10. Le compteur s'arrête à 100 % : au-delà, Claude refuse les requêtes jusqu'au reset.")
        header: [
            Segmented {
                visible: pg.meters.filter(m => !m.estimated).length > 1
                compact: true
                model: pg.meters.filter(m => !m.estimated).map(m => ({ value: m.key, label: pg.shortName(m) }))
                current: pg.chartMeter
                onPicked: (v) => pg.chartMeter = v
            }
        ]
        WeekChart {
            Layout.fillWidth: true
            Layout.preferredHeight: pg.medium ? 290 : 230
            meter: pg.chartM || ({})
        }
        Legend {
            items: {
                const l = [{ label: qsTr("Mesuré"), color: Theme.accent, line: true }]
                if (pg.hasForecast(pg.chartM)) {
                    l.push({ label: qsTr("Prévision"), color: Theme.opportunity, line: true, dashed: true })
                    l.push({ label: qsTr("Fin probable (8 chances sur 10)"), color: Theme.alpha(Theme.opportunity, 0.35) })
                }
                l.push({ label: qsTr("Limite 100 %"), color: Theme.alpha(Theme.danger, 0.7), line: true })
                return l
            }
        }
    }

    // ---------------------------------------------------------------- live
    Card {
        visible: Backend.hasData && pg.tab === "today"
        title: qsTr("En ce moment")
        subtitle: qsTr("Sessions actives ces %1 dernières minutes").arg(pg.live.window_minutes || 10)
        info: qsTr("Qui consomme ton quota en ce moment, en points par heure du compteur hebdo. « Hors de cette machine » : usage vu par le compteur mais sans transcription ici (web, mobile, cloud, autre ordinateur).")
        header: [
            Chip {
                visible: (pg.live.meter_pts_per_h || 0) > 0
                text: Fmt.rate(pg.live.meter_pts_per_h)
                tone: (pg.live.meter_pts_per_h || 0) >= 6 ? "danger" : ((pg.live.meter_pts_per_h || 0) >= 3 ? "warn" : "")
                strong: true
                tip: qsTr("Total vu par le compteur, toutes sources.")
            }
        ]
        EmptyState {
            visible: (pg.live.sessions || []).length === 0
            icon: "agents"
            title: qsTr("Aucune session active")
            text: Backend.stale ? qsTr("Le collecteur est arrêté : rien n'est suivi en direct.") : qsTr("Rien n'a consommé de quota ces dernières minutes.")
        }
        Repeater {
            model: pg.live.sessions || []
            delegate: ColumnLayout {
                id: srow
                required property var modelData
                required property int index
                spacing: 10
                Layout.fillWidth: true
                Rectangle { visible: srow.index > 0; Layout.fillWidth: true; height: 1; color: Theme.border }
                RowLayout {
                    Layout.fillWidth: true
                    spacing: 12
                    FamilyDot { family: (srow.modelData.mode || "").split(":")[0]; Layout.alignment: Qt.AlignTop; Layout.topMargin: 5 }
                    ColumnLayout {
                        spacing: 3
                        Layout.fillWidth: true
                        Text {
                            text: srow.modelData.title || qsTr("Session sans titre")
                            color: Theme.text
                            font.pixelSize: Theme.fsBody
                            font.weight: Font.Medium
                            elide: Text.ElideRight
                            Layout.fillWidth: true
                        }
                        Text {
                            text: [srow.modelData.project, Fmt.entrypoint(srow.modelData.entrypoint),
                                   srow.modelData.agents > 0 ? (srow.modelData.agents > 1 ? qsTr("%1 agents") : qsTr("%1 agent")).arg(srow.modelData.agents) : ""]
                                  .filter(s => s && s.length).join(" · ")
                            color: Theme.text3
                            font.pixelSize: Theme.fsSmall
                            elide: Text.ElideRight
                            Layout.fillWidth: true
                        }
                    }
                    ColumnLayout {
                        spacing: 4
                        Text {
                            Layout.alignment: Qt.AlignRight
                            text: Fmt.rate(srow.modelData.pts_per_h)
                            color: srow.modelData.pts_per_h >= 4 ? Theme.warn : Theme.text
                            font.pixelSize: Theme.fsBody + 1
                            font.weight: Font.DemiBold
                        }
                        Chip {
                            Layout.alignment: Qt.AlignRight
                            implicitHeight: 20
                            text: Fmt.mode(srow.modelData.mode)
                        }
                    }
                }
            }
        }
        Rectangle {
            visible: (pg.live.sessions || []).length > 0 || (pg.live.non_local_pts_per_h || 0) > 0
            Layout.fillWidth: true
            implicitHeight: 40
            radius: 10
            color: Theme.surface2
            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: 12
                anchors.rightMargin: 12
                spacing: 10
                Icon { name: "cloud"; size: 16; color: Theme.text3 }
                Text {
                    text: qsTr("Hors de cette machine")
                    color: Theme.text2
                    font.pixelSize: Theme.fsSmall
                    Layout.fillWidth: true
                    elide: Text.ElideRight
                }
                Text {
                    text: Fmt.rate(pg.live.non_local_pts_per_h)
                    color: Theme.text
                    font.pixelSize: Theme.fsSmall
                    font.weight: Font.DemiBold
                }
            }
            HoverHandler { id: nlh }
            Tip { visible: nlh.hovered; text: qsTr("Points que le compteur a pris sans transcription sur cet ordinateur : claude.ai, mobile, sessions cloud ou une autre machine.") }
        }
        // today: time spent with the user at the keyboard, and time agents worked alone
        Text {
            visible: pg.today.human_hours !== undefined && (pg.today.human_hours + (pg.today.autonomous_hours || 0)) > 0
            text: qsTr("Aujourd'hui : %1 avec toi · %2 d'agents en autonomie").arg(Fmt.hours(pg.today.human_hours)).arg(Fmt.hours(pg.today.autonomous_hours))
            color: Theme.text3
            font.pixelSize: Theme.fsSmall
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
            HoverHandler { id: hah }
            Tip { visible: hah.hovered; text: qsTr("Heures de la journée où tu as écrit au moins un message, et heures où des agents ont travaillé sans toi.") }
        }
    }

    // ---------------------------------------------------------------- "Planifier"
    GridLayout {
        visible: Backend.hasData && pg.tab === "plan"
        columns: pg.wide ? 2 : 1
        columnSpacing: Theme.gap
        rowSpacing: Theme.gap
        Layout.fillWidth: true
        ModesCard {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.alignment: Qt.AlignTop
            Layout.horizontalStretchFactor: 3
            Layout.preferredWidth: 600
            meters: pg.meters
            modes: pg.modes
        }
        SimulatorCard {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.alignment: Qt.AlignTop
            Layout.horizontalStretchFactor: 2
            Layout.preferredWidth: 400
            meters: pg.meters
            modes: pg.modes
            now: Backend.now
        }
    }

    // ---------------------------------------------------------------- alerts
    Card {
        visible: Backend.hasData && pg.tab === "today" && (pg.d.alerts || []).length > 0
        title: qsTr("Alertes récentes")
        subtitle: qsTr("Notifications envoyées ces dernières 24 h")
        Repeater {
            model: pg.d.alerts || []
            delegate: RowLayout {
                required property var modelData
                spacing: 12
                Layout.fillWidth: true
                Rectangle {
                    width: 30; height: 30; radius: 10
                    color: Theme.toneSoft(parent.modelData.tone, 0.16)
                    Icon { anchors.centerIn: parent; size: 16; name: parent.parent.modelData.tone === "opportunity" ? "trendUp" : "bell"; color: Theme.tone(parent.parent.modelData.tone) }
                }
                ColumnLayout {
                    spacing: 2
                    Layout.fillWidth: true
                    Text { text: parent.parent.modelData.title; color: Theme.text; font.pixelSize: Theme.fsBody; font.weight: Font.Medium; elide: Text.ElideRight; Layout.fillWidth: true }
                    Text { visible: text.length > 0; text: parent.parent.modelData.body || ""; color: Theme.text3; font.pixelSize: Theme.fsSmall; elide: Text.ElideRight; Layout.fillWidth: true }
                }
                Text { text: Fmt.relative(parent.modelData.ts, Backend.now); color: Theme.text3; font.pixelSize: Theme.fsSmall }
            }
        }
    }
    Repeater {
        model: Backend.hasData ? (pg.eng.warnings || []) : []
        delegate: Text {
            required property var modelData
            text: "· " + modelData
            color: Theme.text3
            font.pixelSize: Theme.fsSmall
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
        }
    }
    Item { implicitHeight: 4 }
}
