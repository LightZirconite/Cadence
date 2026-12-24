pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import Cadence

// "Plan de la semaine": one small card per day of the window. Past days show what was consumed
// against the plan, today what is spent against what was planned this morning, the following
// days their budget. Today and the following days can be marked "à fond" or "absent"
// (`cld api day-set`): the engine then shares the budget out again between the other days.
// With a limit reset in reserve, a day can also be the one it will be used on
// (`cld api reset-plan`): everything up to 100 can then be spent before it, and the meter
// restarts from zero that day.
Card {
    id: plan
    padding: 20  // eight days still fit a 1280 px window next to the rail
    property var meter: null    // the primary MeterOutput

    readonly property var days: meter ? meter.days || [] : []
    readonly property real target: meter && meter.pace ? meter.pace.target_pct : 97
    // Day modes exist once the engine sends a `mode` with each day; before that, no switch.
    readonly property bool canSetModes: days.some(d => d.mode !== undefined)
    // Today's spending has moved the plan since the start of the day: "9,0 → 8,0" then shows on
    // every card whose budget is no longer the planned one. Small drifts are ignored: within a
    // day the budgets always move by a few tenths.
    readonly property bool planMoved: days.some(d => d.when === "future" && d.planned_pts !== undefined
                                                     && Math.abs(d.budget_pts - d.planned_pts) >= Math.max(0.75, 0.08 * d.planned_pts))
    readonly property int dayStartHour: Backend.config.day_start_hour !== undefined ? Backend.config.day_start_hour : 4
    // What can still be spent today: the same figure as the "Budget du jour" tile.
    readonly property real todayLeft: {
        const p = meter ? meter.pace || {} : {}
        if (p.today_budget_pts !== undefined) return p.today_budget_pts
        const t = days.find(d => d.when === "today")
        return t ? Math.max(0, t.budget_pts - t.actual_pts) : 0
    }

    // Limit resets held (declared in the settings). The one a day switch acts on: the one
    // already planned (it moves), else a weekly one, else the first.
    readonly property var grants: ((Backend.dashboard.engine || {}).resets || {}).grants || []
    readonly property bool canPlanReset: grants.length > 0 && canSetModes
    readonly property var grantToPlan: grants.find(g => g.planned_at) || grants.find(g => g.kind === "weekly") || grants[0] || null
    function grantOn(d) { return grants.find(g => g.planned_at && g.planned_at >= d.start && g.planned_at < d.end) || null }

    // A `day-set` in flight: the switch shows the requested mode at once, the numbers follow
    // with the recomputed dashboard.
    property string pendingDate: ""
    property string pendingMode: ""
    property int pendingId: -1
    // A `reset-plan` in flight on that day: "on" | "off" | "".
    property string pendingReset: ""
    // The last limit reset seen on the meter this week: nobody has to declare it.
    readonly property var usedReset: {
        const l = ((meter || {}).resets || []).filter(r => r.kind !== "plan_change")
        return l.length ? l[l.length - 1] : null
    }
    // Spent today on the current allowance: what came before a reset used today is given back.
    readonly property real todaySpent: {
        const p = meter ? meter.pace || {} : {}
        if (p.today_spent_pts !== undefined) return p.today_spent_pts
        const t = days.find(d => d.when === "today")
        return t ? t.actual_pts : 0
    }
    // Declaring a first reset from here (the full list lives in the settings).
    property bool declaring: false
    property int addId: -1
    property string addError: ""

    // Local date of a day of the plan, as `day-set --date` expects it. A day starts at the
    // rollover hour, so a first day cut by the window bounds may begin after midnight.
    function dayTs(d) { return Fmt.localHour(d.start) < dayStartHour ? d.start - 12 * 3600 : d.start }
    function isoDate(d) { return Fmt.isoDate(dayTs(d)) }
    function setMode(d, mode) {
        if (pendingId >= 0 || pendingDate.length > 0) return
        pendingDate = isoDate(d)
        pendingMode = mode
        pendingReset = ""
        pendingId = Backend.setDayMode(pendingDate, mode)
    }
    // Plan the reset on that day, or forget the plan when it is already there.
    function planReset(d) {
        if (pendingId >= 0 || pendingDate.length > 0) return
        const on = grantOn(d)
        const g = on || grantToPlan
        if (!g) return
        pendingDate = isoDate(d)
        pendingMode = d.mode || "normal"
        pendingReset = on ? "off" : "on"
        pendingId = Backend.call("reset-plan", { _: [g.id], date: on ? "none" : pendingDate })
    }
    Connections {
        target: Backend
        function onResult(id, data) {
            if (id === plan.addId) {
                // the reset is declared: the recomputed dashboard brings its switch on the days
                plan.addId = -1
                plan.declaring = false
                if (!Backend.fixtureMode) Backend.refresh()
                return
            }
            if (id !== plan.pendingId) return
            plan.pendingId = -1
            if (plan.pendingReset.length > 0) {
                // the plan of the week depends on it: recompute (the demonstration data cannot)
                if (Backend.fixtureMode) { plan.pendingDate = ""; plan.pendingReset = ""; return }
                Backend.refresh()
            }
            giveUp.restart()
        }
        function onFailed(id, message) {
            if (id === plan.addId) { plan.addId = -1; plan.addError = message; return }
            if (id !== plan.pendingId) return
            plan.pendingId = -1
            plan.pendingDate = ""
            plan.pendingReset = ""
            Backend.toast(qsTr("Le jour n'a pas pu être modifié : %1").arg(message))
        }
        function onDashboardChanged() {
            if (plan.pendingId < 0) { plan.pendingDate = ""; plan.pendingReset = ""; giveUp.stop() }
        }
    }
    // No new dashboard after the answer (the recomputation failed): back to what is known.
    Timer { id: giveUp; interval: 8000; onTriggered: { plan.pendingDate = ""; plan.pendingReset = "" } }

    title: qsTr("Plan de la semaine")
    subtitle: qsTr("Ce que tu peux dépenser chaque jour pour finir la semaine à %1 · 1 point = 1 % du quota de la semaine").arg(Fmt.pct(target))
    info: qsTr("Chaque jour reçoit une part de ce qu'il reste, selon tes heures habituelles. Jours passés : ce que tu as consommé, contre ce que tu pouvais dépenser ce matin-là. Un reset utilisé efface ce qui précède : le compteur repart de zéro et le plan aussi. Aujourd'hui : dépensé, sur ce qui était prévu ce matin. Jours suivants : leur budget et le niveau du compteur en fin de journée si tu le respectes. Les jours où tu travailles d'habitude reçoivent plus. Le plan s'adapte : si tu dépenses plus aujourd'hui, les jours suivants baissent (« 9,0 → 8,0 »), et inversement.")

    component ModeSwitch: Rectangle {
        id: sw
        property string icon: ""
        property bool on: false
        property bool busy: false
        property color tint: Theme.text
        property string tip: ""
        // False while the icon would cross an edge of the scrolling strip: with the software
        // scene graph a Shape is not clipped by the Flickable and would be drawn over the card's
        // border.
        property bool iconShown: true
        readonly property alias hovered: swArea.containsMouse
        signal picked()
        // three switches when a reset can be planned: narrower, to fit the smallest card
        width: plan.canPlanReset ? 26 : 34
        height: 24
        radius: 8
        opacity: busy ? 0.5 : 1
        color: on ? Theme.alpha(tint, Theme.dark ? 0.22 : 0.14)
                  : Theme.alpha(Theme.surface3, swArea.containsMouse ? 1 : (Theme.dark ? 0.75 : 0.9))
        border.width: on ? 1 : 0
        border.color: Theme.alpha(tint, 0.6)
        Icon {
            anchors.centerIn: parent
            visible: sw.iconShown
            name: sw.icon
            size: 14
            stroke: sw.on ? 2 : 1.7
            color: sw.on ? sw.tint : Theme.text2
        }
        MouseArea {
            id: swArea
            anchors.fill: parent
            hoverEnabled: true
            enabled: !sw.busy
            cursorShape: Qt.PointingHandCursor
            onClicked: sw.picked()
        }
        Tip { visible: swArea.containsMouse && sw.tip.length > 0; text: sw.tip }
    }

    Flickable {
        id: strip
        Layout.fillWidth: true
        Layout.preferredHeight: dayRow.implicitHeight
        // From the number of days, not from the row: a new dashboard rebuilds the cards, and the
        // strip must stay where the user scrolled it (they may just have switched a day).
        readonly property int count: plan.days.length
        contentWidth: count > 0 ? count * dayRow.cw + (count - 1) * dayRow.spacing : 0
        contentHeight: dayRow.implicitHeight
        clip: true
        interactive: contentWidth > width
        flickableDirection: Flickable.HorizontalFlick
        boundsBehavior: Flickable.StopAtBounds

        // On a narrow window the strip scrolls: start on today, with a bit of yesterday showing.
        function showToday() {
            const i = plan.days.findIndex(d => d.when === "today")
            const max = Math.max(0, contentWidth - width)
            contentX = i < 0 ? 0 : Math.max(0, Math.min(max, i * (dayRow.cw + dayRow.spacing) - dayRow.cw * 0.4))
        }
        onWidthChanged: showToday()
        onCountChanged: showToday()
        Component.onCompleted: showToday()

        Row {
            id: dayRow
            spacing: 6
            readonly property real cw: Math.max(108, Math.floor((strip.width - spacing * (plan.days.length - 1)) / Math.max(1, plan.days.length)))
            Repeater {
                model: plan.days
                delegate: Rectangle {
                    id: dc
                    required property var modelData
                    readonly property var dd: modelData
                    readonly property bool today: dd.when === "today"
                    readonly property bool past: dd.when === "past"
                    readonly property string iso: plan.isoDate(dd)
                    readonly property bool pending: !past && plan.pendingDate === iso
                    readonly property string mode: pending ? plan.pendingMode : (dd.mode || "normal")
                    readonly property bool intense: mode === "intense"
                    readonly property bool away: mode === "away"
                    // the limit reset planned on this day, if any (the requested state while it is sent)
                    readonly property var grant: plan.grantOn(dd)
                    readonly property bool reset: pending && plan.pendingReset.length > 0 ? plan.pendingReset === "on" : !!grant
                    readonly property bool resetUsed: !!dd.reset_used
                    readonly property real planned: dd.planned_pts !== undefined ? dd.planned_pts : dd.budget_pts
                    readonly property bool moved: plan.planMoved && !past && !today
                                                  && Fmt.num(planned, 1) !== Fmt.num(dd.budget_pts, 1)
                    width: dayRow.cw
                    height: 132 + (plan.planMoved ? 16 : 0)
                    radius: 12
                    color: intense ? Theme.toneSoft("opportunity", Theme.dark ? 0.13 : 0.08)
                         : today ? Theme.accentSoft : Theme.surface2
                    border.width: 1
                    border.color: today ? Theme.alpha(Theme.accent, 0.6)
                                : intense ? Theme.alpha(Theme.opportunity, 0.5) : Theme.border

                    // whether the span [a, b] of this card (its own coordinates) is inside the strip
                    function shown(a, b) { return x + a >= strip.contentX - 0.5 && x + b <= strip.contentX + strip.width + 0.5 }

                    HoverHandler { id: cardHover }
                    Tip {
                        visible: cardHover.hovered && !pushSw.hovered && !awaySw.hovered && !resetSw.hovered
                        text: {
                            const d = dc.dd
                            const pts = v => qsTr("%1\u00a0pts").arg(Fmt.num(v, 1))   // one decimal, like the card
                            const name = Fmt.dayLong(plan.dayTs(d)).split(" ")[0]
                            const Name = name.charAt(0).toUpperCase() + name.slice(1)
                            const used = dc.resetUsed && plan.usedReset
                                         ? "\n" + qsTr("Reset utilisé à %1 : le compteur est reparti de %2.").arg(Fmt.time(plan.usedReset.ts)).arg(Fmt.pct(plan.usedReset.to_pct)) : ""
                            if (dc.past)
                                return qsTr("%1 : %2 consommés pour %3 prévus. Compteur en fin de journée : %4.")
                                    .arg(Name).arg(pts(d.actual_pts)).arg(pts(d.budget_pts)).arg(Fmt.pct(d.end_pct_expected)) + used
                            if (dc.today)
                                return qsTr("Aujourd'hui : %1 dépensés sur %2 prévus ce matin. Tu peux encore dépenser %3 d'ici la fin de la journée en restant sur la cible ; le compteur serait alors à %4.")
                                    .arg(pts(plan.todaySpent)).arg(pts(dc.planned)).arg(pts(plan.todayLeft)).arg(Fmt.pct(d.end_pct_budget)) + used
                            let s = qsTr("%1 : budget de %2").arg(Name).arg(pts(d.budget_pts))
                            if (dc.grant) s = qsTr("%1 : reset prévu ce matin-là, le compteur repart de zéro. Budget de %2").arg(Name).arg(pts(d.budget_pts))
                            if (dc.moved) s += qsTr(" (%1 prévus ce matin)").arg(pts(dc.planned))
                            s += qsTr(". À ton rythme habituel tu en dépenserais %1. En suivant le plan, le compteur serait à %2 en fin de journée.")
                                .arg(pts(d.expected_pts)).arg(Fmt.pct(d.end_pct_budget))
                            return s
                        }
                    }

                    Column {
                        anchors.left: parent.left
                        anchors.right: parent.right
                        anchors.top: parent.top
                        anchors.margins: 11
                        spacing: 3
                        opacity: dc.away ? 0.55 : 1
                        Item {
                            width: parent.width
                            height: dayName.implicitHeight
                            Text {
                                id: dayName
                                text: dc.today ? qsTr("Aujourd'hui") : dc.dd.label
                                color: dc.today ? Theme.text : Theme.text2
                                font.pixelSize: Theme.fsSmall
                                font.weight: Font.DemiBold
                            }
                            Text {
                                anchors.right: parent.right
                                anchors.baseline: dayName.baseline
                                visible: (dc.intense || dc.reset || dc.resetUsed) && dayName.implicitWidth + implicitWidth + 6 <= parent.width
                                text: dc.reset || dc.resetUsed ? qsTr("reset") : qsTr("à fond")
                                color: dc.reset || dc.resetUsed ? Theme.accent : Theme.opportunity
                                font.pixelSize: Theme.fsMicro
                                font.weight: Font.DemiBold
                            }
                        }
                        Text {
                            text: dc.away && !dc.past && !dc.today ? qsTr("Absent")
                                : qsTr("%1 pts").arg(Fmt.num(dc.today ? plan.todaySpent : dc.past ? dc.dd.actual_pts : dc.dd.budget_pts, 1))
                            color: Theme.text
                            font.pixelSize: 20
                            font.weight: Font.DemiBold
                        }
                        Text {
                            visible: plan.planMoved && !dc.past && !dc.today
                            width: parent.width
                            height: 13
                            elide: Text.ElideRight
                            color: Theme.text2
                            font.pixelSize: Theme.fsMicro
                            font.weight: Font.Medium
                            text: dc.moved ? Fmt.num(dc.planned, 1) + " → " + Fmt.num(dc.dd.budget_pts, 1) : ""
                        }
                        Text {
                            width: parent.width
                            elide: Text.ElideRight
                            // clearly above the day's plan (the engine's "over"): a quiet amber, not an alarm
                            color: dc.today && dc.dd.status === "over" ? Theme.warn : Theme.text3
                            font.pixelSize: Theme.fsMicro
                            text: dc.past ? qsTr("budget %1").arg(Fmt.num(dc.dd.budget_pts, 1))
                                : dc.today ? qsTr("sur %1 prévus").arg(Fmt.num(dc.planned, 1))
                                : qsTr("soir \u2248 %1").arg(Fmt.pct(dc.dd.end_pct_budget))
                        }
                        Text {
                            width: parent.width
                            elide: Text.ElideRight
                            color: Theme.text3
                            font.pixelSize: Theme.fsMicro
                            visible: dc.today
                            text: qsTr("reste %1 pts").arg(Fmt.num(plan.todayLeft, 1))
                        }
                    }

                    // bottom row: how the day went (past), or the day's mode (today and after)
                    Chip {
                        visible: dc.past && (dc.dd.status || "").length > 0
                        anchors.left: parent.left
                        anchors.bottom: parent.bottom
                        anchors.margins: 11
                        implicitHeight: 20
                        // A day above its budget is not an alarm: the following days absorb it.
                        text: dc.dd.status === "over" ? qsTr("au-dessus") : (dc.dd.status === "under" ? qsTr("en dessous") : qsTr("ok"))
                        tone: dc.dd.status === "over" ? "warn" : (dc.dd.status === "under" ? "opportunity" : "ok")
                    }
                    Row {
                        id: modeRow
                        visible: !dc.past && plan.canSetModes
                        anchors.left: parent.left
                        anchors.bottom: parent.bottom
                        anchors.margins: 10
                        spacing: 5
                        ModeSwitch {
                            id: pushSw
                            icon: "bolt"
                            iconShown: dc.shown(modeRow.x + x + 10, modeRow.x + x + width - 10)
                            on: dc.intense
                            busy: plan.pendingDate.length > 0
                            tint: Theme.opportunity
                            tip: dc.intense ? qsTr("Jour « à fond ». Cliquer pour revenir à un jour normal.")
                                            : qsTr("À fond : tu comptes pousser ce jour-là. Son budget grossit, celui des autres jours baisse.")
                            onPicked: plan.setMode(dc.dd, dc.intense ? "normal" : "intense")
                        }
                        ModeSwitch {
                            id: awaySw
                            icon: "moon"
                            iconShown: dc.shown(modeRow.x + x + 10, modeRow.x + x + width - 10)
                            on: dc.away
                            busy: plan.pendingDate.length > 0
                            tint: Theme.text2
                            tip: dc.away ? qsTr("Jour « absent ». Cliquer pour revenir à un jour normal.")
                                         : qsTr("Absent : tu ne seras pas là ce jour-là. Son budget va aux autres jours.")
                            onPicked: plan.setMode(dc.dd, dc.away ? "normal" : "away")
                        }
                        ModeSwitch {
                            id: resetSw
                            visible: plan.canPlanReset
                            icon: "refresh"
                            iconShown: dc.shown(modeRow.x + x + 6, modeRow.x + x + width - 6)
                            on: dc.reset
                            busy: plan.pendingDate.length > 0
                            tint: Theme.accent
                            tip: {
                                if (dc.grant)
                                    return qsTr("%1 prévu ce jour-là. %2\nCliquer pour ne plus le prévoir.").arg(dc.grant.label).arg(dc.grant.advice)
                                const g = plan.grantToPlan
                                if (!g) return ""
                                if (g.kind !== "weekly")
                                    return qsTr("Prévoir mon %1 ce jour-là : Cadence dira ce qu'il rendra.").arg(g.label.charAt(0).toLowerCase() + g.label.slice(1))
                                const gain = dc.dd.reset_gain_pts || 0
                                return qsTr("Prévoir mon reset ce jour-là : ")
                                     + (gain >= 10 ? qsTr("jusqu'à +%1\u00a0pts à consommer cette semaine.").arg(Fmt.num(gain, 0))
                                                   : qsTr("presque sans effet ce jour-là (pas assez à rendre, ou plus assez de temps après)."))
                                     + "\n" + qsTr("Avant ce jour tu peux tout dépenser jusqu'à 100\u00a0%, puis le compteur repart de zéro.")
                            }
                            onPicked: plan.planReset(dc.dd)
                        }
                    }
                }
            }
        }
    }

    // the idea, in one line
    RowLayout {
        visible: plan.canSetModes
        Layout.fillWidth: true
        spacing: 6
        Icon { name: "bolt"; size: 14; color: Theme.opportunity; Layout.alignment: Qt.AlignTop; Layout.topMargin: 1 }
        Text { text: qsTr("à fond"); color: Theme.text2; font.pixelSize: Theme.fsSmall; font.weight: Font.Medium; Layout.alignment: Qt.AlignTop }
        Icon { name: "moon"; size: 14; color: Theme.text2; Layout.alignment: Qt.AlignTop; Layout.topMargin: 1; Layout.leftMargin: 6 }
        Text { text: qsTr("absent"); color: Theme.text2; font.pixelSize: Theme.fsSmall; font.weight: Font.Medium; Layout.alignment: Qt.AlignTop }
        Icon { visible: plan.canPlanReset; name: "refresh"; size: 14; color: Theme.accent; Layout.alignment: Qt.AlignTop; Layout.topMargin: 1; Layout.leftMargin: 6 }
        Text { visible: plan.canPlanReset; text: qsTr("reset"); color: Theme.text2; font.pixelSize: Theme.fsSmall; font.weight: Font.Medium; Layout.alignment: Qt.AlignTop }
        Text {
            text: plan.canPlanReset ? qsTr("Dis quand tu veux pousser, quand tu ne seras pas là, ou quel jour tu comptes utiliser ton reset : le budget des autres jours s'adapte.")
                                    : qsTr("Dis quand tu veux pousser ou quand tu ne seras pas là : le budget des autres jours s'adapte.")
            color: Theme.text3
            font.pixelSize: Theme.fsSmall
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
            Layout.leftMargin: 6
        }
    }

    // Limit resets. Declared ones bring the reset switch on the days above; with none declared
    // nothing would say the feature exists, so this line is the way in.
    ColumnLayout {
        visible: plan.canSetModes && plan.grants.length === 0
        Layout.fillWidth: true
        spacing: 8
        Rectangle { Layout.fillWidth: true; height: 1; color: Theme.border }
        RowLayout {
            Layout.fillWidth: true
            spacing: 8
            Icon { name: "refresh"; size: 14; color: Theme.accent; Layout.alignment: Qt.AlignVCenter }
            Text {
                text: plan.usedReset
                      ? qsTr("Reset du %1 détecté tout seul, rien à déclarer. S'il t'en reste un autre à utiliser, déclare-le : Cadence dira quand il rapporte le plus.").arg(Fmt.dateTime(plan.usedReset.ts))
                      : qsTr("Claude t'a offert un reset (« Reset for free ») ? Déclare-le : tu pourras le placer sur un jour, et Cadence dira ce qu'il rapporte.")
                color: Theme.text3
                font.pixelSize: Theme.fsSmall
                wrapMode: Text.WordWrap
                Layout.fillWidth: true
            }
            Button {
                visible: !plan.declaring
                text: qsTr("Déclarer un reset")
                icon: "plus"
                compact: true
                onClicked: plan.declaring = true
            }
        }
        Flow {
            visible: plan.declaring
            Layout.fillWidth: true
            spacing: 10
            Segmented {
                id: newKind
                model: [{ value: "weekly", label: qsTr("Hebdomadaire") }, { value: "fable", label: "Fable" }]
                current: "weekly"
            }
            Field { id: newExpiry; implicitWidth: 190; placeholderText: qsTr("expire le jj/mm/aaaa") }
            Button {
                text: qsTr("Ajouter")
                icon: "plus"
                kind: "primary"
                onClicked: {
                    if (plan.addId >= 0) return
                    const args = { kind: newKind.current }
                    if (newExpiry.text.trim().length) {
                        const day = Fmt.parseDate(newExpiry.text)
                        if (!day) { plan.addError = qsTr("Date attendue au format jj/mm/aaaa (ou laisse vide si tu ne la connais pas)."); return }
                        args.expires = String(Math.round(day) + 86399)   // until the end of that day
                    }
                    plan.addError = ""
                    plan.addId = Backend.call("reset-add", args)
                    newExpiry.text = ""
                }
            }
            Button { text: qsTr("Annuler"); kind: "ghost"; onClicked: { plan.declaring = false; plan.addError = "" } }
        }
        Text {
            visible: plan.addError.length > 0
            text: plan.addError
            color: Theme.danger
            font.pixelSize: Theme.fsSmall
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
        }
    }
}
