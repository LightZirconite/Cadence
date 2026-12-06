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
                out.push({ meter: shortName(m), ts: r.ts, from: r.from_pct, to: r.to_pct, back: r.given_back_pts, scoped: r.kind === "scoped_reset" })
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
        if (m.used_pct_est >= 99.5) return "danger"
        if (!hasForecast(m)) return "info"
        if (f.p_hit >= 0.5) return "danger"
        if (f.p_hit >= 0.2) return "warn"
        if (f.waste_pts_p50 >= 15) return "opportunity"
        return "ok"
    }
    // Projected demand >= 100: lead with the moment the limit is reached, then the demand itself.
    function overshoot(m) { return hasForecast(m) && m.forecast.p50 >= 100 }
    function demandText(v) { return v > 200 ? "plus de 200\u202f%" : "\u2248\u00a0" + Fmt.pct(v) }
    // The meter stops at 100: a range past it reads "plus de 100 %", never "48–1 905".
    function rangeText(f) {
        if (!f) return ""
        if (f.p10 >= 100) return "bloqué dans presque tous les cas"
        if (f.p90 > 100) return "de " + Fmt.pct(f.p10) + " à plus de 100\u202f%"
        return "de " + Fmt.pct(f.p10) + " à " + Fmt.pct(f.p90)
    }
    function forecastLine(m) {
        if (!hasForecast(m)) return importing ? "prévision après l'import" : "pas encore de prévision"
        const f = m.forecast
        if (overshoot(m)) {
            return f.hit_ts_p50 ? "100\u00a0% atteint " + Fmt.day(f.hit_ts_p50) + " vers " + Fmt.time(f.hit_ts_p50)
                                : "100\u00a0% atteint avant le reset"
        }
        return "prévision " + Fmt.pct(f.p50) + " (" + Fmt.num(f.p10) + "–" + Fmt.num(f.p90) + ")"
    }
    function forecastNote(m) {
        return overshoot(m) ? "demande projetée " + demandText(m.forecast.p50) : ""
    }
    function shortName(m) { return m.key === "weekly_all" ? "Tous modèles" : m.label.replace("Hebdo · ", "") }

    title: "Aujourd'hui"
    subtitle: primary ? "Semaine du " + Fmt.range(primary.window_start, primary.window_end).replace("\u2009–\u2009", " au ") + ", reset " + Fmt.dateTime(primary.window_end) : ""
    headerRight: [
        Chip {
            visible: Backend.hasData
            dotColor: Theme.tone(FreshState.tone)
            text: FreshState.label
            tip: FreshState.explanation
        },
        Chip {
            visible: !!pg.primary
            icon: "clock"
            text: pg.primary ? "Reset " + Fmt.relative(pg.primary.window_end, Backend.now) : ""
            tip: pg.primary ? "Le compteur repart de zéro " + Fmt.dateTime(pg.primary.window_end) + "." : ""
        },
        Chip {
            visible: pg.held.length > 0
            icon: "refresh"
            // the count only: what to do with them is in the advice (when one is pressing) and
            // under the gauge (when there is nothing to do yet)
            readonly property bool urgent: pg.held.some(g => g.action === "now" || g.action === "soon")
            text: pg.held.length + (pg.held.length > 1 ? " resets en réserve" : " reset en réserve")
            tone: urgent ? "opportunity" : ""
            tip: pg.heldGroups.map(g => g.label + (g.count > 1 ? " ×" + g.count : "") + " : " + g.advice).join("\n\n")
                 + "\n\nÀ déclencher dans Claude : Réglages > Utilisation."
        },
        Chip {
            visible: !!(pg.eng.regime && pg.eng.regime.label)
            text: pg.eng.regime ? pg.eng.regime.label : ""
            tone: pg.eng.regime && pg.eng.regime.current === "free" ? "opportunity" : ""
            tip: {
                const r = pg.eng.regime || {}
                const basis = { calendar: "d'après ton calendrier", detected: "détecté d'après ton rythme",
                                prior: "par défaut, en attendant des données", single: "un seul régime connu" }[r.basis] || ""
                return "Type de semaine " + basis + ". Les prévisions comparent cette semaine aux semaines du même type."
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
        title: "Pas encore de données"
        text: Backend.cldAvailable ? "Le collecteur n'a encore rien écrit. Lance « cld daemon » ou attends le premier cycle."
                                   : "Installe Cadence (programme « cld ») pour commencer le suivi."
    }

    Segmented {
        visible: Backend.hasData
        model: [{ value: "today", label: "Vue d'ensemble" }, { value: "plan", label: "Planifier" }]
        current: pg.tab
        onPicked: (v) => pg.tab = v
    }

    // ---------------------------------------------------------------- hero + advice
    // Three plain answers, in this order: where the week lands, the risk of being blocked,
    // what can be spent today. Everything else (ranges, pace, rates) lives in the tooltips.
    GridLayout {
        visible: Backend.hasData && pg.tab === "today"
        columns: pg.wide ? 2 : 1
        columnSpacing: Theme.gap
        rowSpacing: Theme.gap
        Layout.fillWidth: true

        Card {
            id: hero
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.horizontalStretchFactor: 3
            Layout.preferredWidth: 600
            padding: 22
            readonly property bool stack: width < 520
            readonly property real gaugeSize: Math.min(stack ? 220 : 210, width - 44)
            readonly property var m: pg.primary
            readonly property var f: m && m.forecast ? m.forecast : ({})
            readonly property var pace: m && m.pace ? m.pace : ({})
            readonly property bool fc: pg.hasForecast(m)
            readonly property real spent: pace.today_spent_pts || 0
            readonly property real todayLeft: pace.today_budget_pts || 0
            readonly property real planned: pace.today_planned_pts > 0 ? pace.today_planned_pts : spent + todayLeft

            GridLayout {
                columns: hero.stack ? 1 : 2
                columnSpacing: 26
                rowSpacing: 18
                Layout.fillWidth: true

                ColumnLayout {
                    spacing: 4
                    Layout.alignment: Qt.AlignHCenter | Qt.AlignTop
                    Gauge {
                        Layout.alignment: Qt.AlignHCenter
                        Layout.preferredWidth: hero.gaugeSize
                        Layout.preferredHeight: hero.gaugeSize * 0.92
                        value: hero.m ? hero.m.used_pct_est : 0
                        ideal: hero.pace.ideal_now_pct !== undefined ? hero.pace.ideal_now_pct : null
                        toneColor: Theme.tone(pg.meterTone(hero.m))
                        thickness: hero.gaugeSize * 0.075
                        subText: "utilisés cette semaine"
                        centerSize: hero.gaugeSize * 0.21
                        muted: !!(hero.m && hero.m.stale)
                        HoverHandler { id: gh }
                        Tip {
                            visible: gh.hovered
                            text: "Ton compteur hebdo (tous modèles), tel que Claude l'affiche : 100 % = bloqué jusqu'au reset.\nLe petit trait marque où tu devrais être maintenant pour finir la semaine à "
                                  + Fmt.pct(hero.pace.target_pct || 97) + " en suivant tes heures habituelles."
                        }
                    }
                    Text {
                        Layout.alignment: Qt.AlignHCenter
                        text: hero.m ? "Reset " + Fmt.dateTime(hero.m.window_end) : ""
                        color: Theme.text3
                        font.pixelSize: Theme.fsSmall
                    }
                    Chip {
                        Layout.alignment: Qt.AlignHCenter
                        visible: !!(hero.m && hero.m.stale)
                        text: "mesure ancienne"
                        tone: "warn"
                        tip: "La dernière mesure date de " + (hero.m ? Fmt.dateTime(hero.m.last_sample_ts) : "") + "."
                    }
                }

                ColumnLayout {
                    spacing: 16
                    Layout.fillWidth: true
                    Layout.alignment: Qt.AlignVCenter

                    // 1. where the week lands
                    Answer {
                        label: "Fin de semaine prévue"
                        value: !hero.fc ? "—"
                             : hero.f.p50 >= 100 ? "bloqué" : "≈ " + Fmt.pct(hero.f.p50)
                        valueColor: !hero.fc ? Theme.text : (hero.f.p50 >= 100 ? Theme.danger : (hero.f.p50 >= 90 ? Theme.warn : Theme.text))
                        detail: !hero.fc ? (pg.importing ? "Prévision après l'import de l'historique" : "Pas encore assez de mesures")
                              : hero.f.p50 >= 100
                                ? (hero.f.hit_ts_p50 ? "Limite probablement atteinte " + Fmt.dateTime(hero.f.hit_ts_p50) : "Limite probablement atteinte avant le reset")
                                  + " · à ton rythme il faudrait " + pg.demandText(hero.f.p50)
                              : "Fourchette probable : " + pg.rangeText(hero.f)
                        help: "Où ton compteur devrait être au reset si tu gardes ton rythme habituel. Cadence compare cette semaine à tes semaines passées, et tient compte du fait que tu ralentis quand le compteur est haut. La fourchette couvre 8 chances sur 10."
                    }
                    // 2. risk of being blocked
                    Answer {
                        visible: hero.fc
                        label: "Risque d'être bloqué avant le reset"
                        value: Fmt.pct(Math.round((hero.f.p_hit || 0) * 100))
                        valueColor: (hero.f.p_hit || 0) >= 0.5 ? Theme.danger : ((hero.f.p_hit || 0) >= 0.2 ? Theme.warn : Theme.ok)
                        detail: (hero.f.p_hit || 0) >= 0.5 && hero.f.hit_ts_p50 ? "Au rythme habituel, 100 % " + Fmt.dateTime(hero.f.hit_ts_p50)
                              : (hero.f.p_hit || 0) >= 0.2 ? "Possible si la semaine ressemble à tes semaines chargées"
                              : "Peu probable à ton rythme habituel"
                        help: "Part des scénarios simulés (tirés de tes semaines passées) où le compteur touche 100 % avant le reset."
                    }
                    // 3. today's budget
                    Answer {
                        label: "À dépenser encore aujourd'hui"
                        value: Fmt.num(hero.todayLeft, hero.todayLeft < 10 ? 1 : 0) + " pt" + (hero.todayLeft >= 2 ? "s" : "")
                        valueColor: hero.spent > hero.planned + 0.05 ? Theme.warn : Theme.text
                        detail: Fmt.num(hero.spent, 1) + " dépensé" + (hero.spent >= 2 ? "s" : "") + " sur " + Fmt.num(hero.planned, 1) + " prévus aujourd'hui"
                                + (hero.pace.max_pts_per_day > 0 ? " · au plus " + Fmt.num(hero.pace.max_pts_per_day, 0) + " pts par jour jusqu'au reset" : "")
                        help: "1 point = 1 % de ton quota de la semaine. Le budget du jour répartit ce qui reste jusqu'à la cible ("
                              + Fmt.pct(hero.pace.target_pct || 97) + ") selon tes heures habituelles. Ce n'est pas un mur : dépasser aujourd'hui baisse les jours suivants, rester en dessous les monte."
                    }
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
                                        return name + " : compteur non mesuré par Cadence"
                                               + (pg.hasForecast(m) ? " (estimation ≈ " + (m.forecast.p50 > 150 ? "plus de 150 %" : Fmt.pct(m.forecast.p50)) + " en fin de semaine, peu fiable)" : "")
                                    return name + " : " + Fmt.pct(m.used_pct_est) + " utilisés"
                                           + (pg.hasForecast(m) ? ", fin prévue ≈ " + (m.forecast.p50 >= 100 ? "100 % (bloqué)" : Fmt.pct(m.forecast.p50)) + ", risque " + Fmt.pct(Math.round(m.forecast.p_hit * 100)) : "")
                                }
                            }
                            HoverHandler { id: omh }
                            Tip {
                                visible: omh.hovered
                                text: om.modelData.estimated
                                      ? "Claude a un compteur séparé pour Fable, mais Cadence ne le reçoit pas en ce moment. Le chiffre ne compte que l'usage vu sur cette machine : c'est un minimum, pas une mesure. La vraie valeur est dans Claude (Réglages > Utilisation) ; la page Réglages de Cadence dit pourquoi le compteur manque."
                                      : "Compteur séparé pour Fable : Fable compte deux fois plus vite sur ce compteur que sur le compteur tous modèles."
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
                            Icon { name: "refresh"; size: 13; stroke: 1.8; color: Theme.text3 }
                            Text {
                                Layout.fillWidth: true
                                wrapMode: Text.WordWrap
                                color: Theme.text2
                                font.pixelSize: Theme.fsSmall
                                text: "Reset utilisé " + Fmt.dateTime(ur.modelData.ts) + " · " + ur.modelData.meter + " : "
                                      + Fmt.pct(ur.modelData.from) + " → " + Fmt.pct(ur.modelData.to)
                            }
                            HoverHandler { id: urh }
                            Tip {
                                visible: urh.hovered
                                text: (ur.modelData.scoped
                                       ? "Un reset de modèle ne rend que la part dépensée sur ce modèle : " + Fmt.pts(ur.modelData.back) + " rendus, le reste était déjà consommé."
                                       : "Le compteur est reparti de zéro : " + Fmt.pts(ur.modelData.back) + " rendus.")
                                      + "\nLe reset de la semaine ne bouge pas, et le budget des jours restants repart de la nouvelle valeur."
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
                                text: hg.modelData.label + (hg.modelData.count > 1 ? " ×" + hg.modelData.count : "") + " en réserve : " + hg.modelData.summary
                            }
                            HoverHandler { id: hgh }
                            Tip { visible: hgh.hovered; text: hg.modelData.advice + "\n\nÀ déclencher dans Claude : Réglages > Utilisation." }
                        }
                    }
                }
            }
        }

        // advice
        Card {
            id: adviceCard
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.horizontalStretchFactor: 2
            Layout.preferredWidth: 400
            padding: 22
            tint: Theme.toneSoft(pg.advice.tone || "info", Theme.dark ? 0.07 : 0.05)
            border.color: Theme.alpha(Theme.tone(pg.advice.tone || "info"), Theme.dark ? 0.30 : 0.28)

            RowLayout {
                spacing: 12
                Layout.fillWidth: true
                Rectangle {
                    width: 38; height: 38; radius: 12
                    color: Theme.toneSoft(pg.advice.tone || "info", 0.18)
                    Icon {
                        anchors.centerIn: parent
                        size: 20
                        color: Theme.tone(pg.advice.tone || "info")
                        name: ({ ok: "checkCircle", warn: "alert", danger: "alert", opportunity: "trendUp" })[pg.advice.tone] || "info"
                    }
                }
                Text {
                    text: (({ ok: "Tout va bien", warn: "À surveiller", danger: "Ralentis", opportunity: "Tu as de la marge", info: "Information" })[pg.advice.tone] || "Conseil")
                          + (pg.adviceOther ? " · " + pg.shortName(pg.adviceOther) : "")
                    color: Theme.tone(pg.advice.tone || "info")
                    font.pixelSize: Theme.fsSmall
                    font.weight: Font.DemiBold
                    font.capitalization: Font.AllUppercase
                    font.letterSpacing: 0.6
                    Layout.fillWidth: true
                }
            }
            Text {
                text: pg.advice.title || ""
                color: Theme.text
                font.pixelSize: 21
                font.weight: Font.DemiBold
                font.letterSpacing: -0.3
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
                lineHeight: 1.1
            }
            Text {
                visible: text.length > 0
                text: pg.advice.body || ""
                color: Theme.text2
                font.pixelSize: Theme.fsBody + 1
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
                lineHeight: 1.2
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
                    text: Fmt.num(parent.imp.files_done) + " fichiers lus sur " + Fmt.num(parent.imp.files_total)
                          + " · " + Fmt.num(pg.collector.events_total) + " requêtes déjà comptées"
                    color: Theme.text3
                    font.pixelSize: Theme.fsSmall
                    Layout.fillWidth: true
                    wrapMode: Text.WordWrap
                }
            }
            Repeater {
                model: (pg.advice.actions || []).filter(a => a && a.length > 0).slice(0, 3)
                delegate: Rectangle {
                    required property var modelData
                    required property int index
                    Layout.fillWidth: true
                    implicitHeight: actText.implicitHeight + 18
                    radius: 10
                    color: Theme.dark ? Theme.alpha(Theme.surface2, 0.9) : Theme.alpha(Theme.surface, 0.9)
                    border.width: 1
                    border.color: Theme.border
                    RowLayout {
                        anchors.fill: parent
                        anchors.leftMargin: 12
                        anchors.rightMargin: 12
                        spacing: 10
                        Icon { name: "chevronRight"; size: 15; color: Theme.tone(pg.advice.tone || "info") }
                        Text {
                            id: actText
                            text: parent.parent.modelData
                            color: Theme.text
                            font.pixelSize: Theme.fsBody
                            wrapMode: Text.WordWrap
                            Layout.fillWidth: true
                        }
                    }
                }
            }
            Item { Layout.fillHeight: true }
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
        title: "Ta semaine"
        subtitle: pg.chartM ? pg.chartM.label + " · " + Fmt.range(pg.chartM.window_start, pg.chartM.window_end) : ""
        info: "Ligne pleine : ton compteur, mesuré par Claude (sessions dans le cloud comprises). Ligne pointillée : où il devrait aller si tu gardes ton rythme habituel. Bande claire : là où la semaine finira 8 fois sur 10. Le compteur s'arrête à 100 % : au-delà, Claude refuse les requêtes jusqu'au reset."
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
                const l = [{ label: "Mesuré", color: Theme.accent, line: true }]
                if (pg.hasForecast(pg.chartM)) {
                    l.push({ label: "Prévision", color: Theme.opportunity, line: true, dashed: true })
                    l.push({ label: "Fin probable (8 chances sur 10)", color: Theme.alpha(Theme.opportunity, 0.35) })
                }
                l.push({ label: "Limite 100 %", color: Theme.alpha(Theme.danger, 0.7), line: true })
                return l
            }
        }
    }

    // ---------------------------------------------------------------- live
    Card {
        visible: Backend.hasData && pg.tab === "today"
        title: "En ce moment"
        subtitle: "Sessions actives ces " + (pg.live.window_minutes || 10) + " dernières minutes"
        info: "Qui consomme ton quota en ce moment, en points par heure du compteur hebdo. « Hors de cette machine » : usage vu par le compteur mais sans transcription ici (web, mobile, cloud, autre ordinateur)."
        header: [
            Chip {
                visible: (pg.live.meter_pts_per_h || 0) > 0
                text: Fmt.rate(pg.live.meter_pts_per_h)
                tone: (pg.live.meter_pts_per_h || 0) >= 6 ? "danger" : ((pg.live.meter_pts_per_h || 0) >= 3 ? "warn" : "")
                strong: true
                tip: "Total vu par le compteur, toutes sources."
            }
        ]
        EmptyState {
            visible: (pg.live.sessions || []).length === 0
            icon: "agents"
            title: "Aucune session active"
            text: Backend.stale ? "Le collecteur est arrêté : rien n'est suivi en direct." : "Rien n'a consommé de quota ces dernières minutes."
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
                            text: srow.modelData.title || "Session sans titre"
                            color: Theme.text
                            font.pixelSize: Theme.fsBody
                            font.weight: Font.Medium
                            elide: Text.ElideRight
                            Layout.fillWidth: true
                        }
                        Text {
                            text: [srow.modelData.project, Fmt.entrypoint(srow.modelData.entrypoint),
                                   srow.modelData.agents > 0 ? srow.modelData.agents + (srow.modelData.agents > 1 ? " agents" : " agent") : ""]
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
                    text: "Hors de cette machine"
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
            Tip { visible: nlh.hovered; text: "Points que le compteur a pris sans transcription sur cet ordinateur : claude.ai, mobile, sessions cloud ou une autre machine." }
        }
        // today: time spent with the user at the keyboard, and time agents worked alone
        Text {
            visible: pg.today.human_hours !== undefined && (pg.today.human_hours + (pg.today.autonomous_hours || 0)) > 0
            text: "Aujourd'hui : " + Fmt.hours(pg.today.human_hours) + " avec toi · " + Fmt.hours(pg.today.autonomous_hours) + " d'agents en autonomie"
            color: Theme.text3
            font.pixelSize: Theme.fsSmall
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
            HoverHandler { id: hah }
            Tip { visible: hah.hovered; text: "Heures de la journée où tu as écrit au moins un message, et heures où des agents ont travaillé sans toi." }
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
        title: "Alertes récentes"
        subtitle: "Notifications envoyées ces dernières 24 h"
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
