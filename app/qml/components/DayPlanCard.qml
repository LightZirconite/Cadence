pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import Cadence

// "Plan de la semaine": one small card per day of the window. Past days show what was consumed
// against the plan, today what is spent against what was planned this morning, the following
// days their budget. Today and the following days can be marked "à fond" or "absent"
// (`cld api day-set`): the engine then shares the budget out again between the other days.
Card {
    id: plan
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

    // A `day-set` in flight: the switch shows the requested mode at once, the numbers follow
    // with the recomputed dashboard.
    property string pendingDate: ""
    property string pendingMode: ""
    property int pendingId: -1

    // Local date of a day of the plan, as `day-set --date` expects it. A day starts at the
    // rollover hour, so a first day cut by the window bounds may begin after midnight.
    function dayTs(d) { return Fmt.localHour(d.start) < dayStartHour ? d.start - 12 * 3600 : d.start }
    function isoDate(d) { return Fmt.isoDate(dayTs(d)) }
    function setMode(d, mode) {
        if (pendingId >= 0 || pendingDate.length > 0) return
        pendingDate = isoDate(d)
        pendingMode = mode
        pendingId = Backend.setDayMode(pendingDate, mode)
    }
    Connections {
        target: Backend
        function onResult(id, data) {
            if (id !== plan.pendingId) return
            plan.pendingId = -1
            giveUp.restart()
        }
        function onFailed(id, message) {
            if (id !== plan.pendingId) return
            plan.pendingId = -1
            plan.pendingDate = ""
            Backend.toast("Le jour n'a pas pu être modifié : " + message)
        }
        function onDashboardChanged() {
            if (plan.pendingId < 0) { plan.pendingDate = ""; giveUp.stop() }
        }
    }
    // No new dashboard after the answer (the recomputation failed): back to what is known.
    Timer { id: giveUp; interval: 8000; onTriggered: plan.pendingDate = "" }

    title: "Plan de la semaine"
    subtitle: "Ce que tu peux dépenser chaque jour pour finir la semaine à " + Fmt.pct(target) + " · 1 point = 1 % du quota de la semaine"
    info: "Chaque jour reçoit une part de ce qu'il reste, selon tes heures habituelles. Jours passés : ce que tu as consommé contre le plan. Aujourd'hui : dépensé, sur ce qui était prévu ce matin. Jours suivants : leur budget et le niveau du compteur en fin de journée si tu le respectes. Les jours où tu travailles d'habitude reçoivent plus. Le plan s'adapte : si tu dépenses plus aujourd'hui, les jours suivants baissent (« 9,0 → 8,0 »), et inversement."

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
        width: 36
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
            spacing: 8
            readonly property real cw: Math.max(112, (strip.width - spacing * (plan.days.length - 1)) / Math.max(1, plan.days.length))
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
                        visible: cardHover.hovered && !pushSw.hovered && !awaySw.hovered
                        text: {
                            const d = dc.dd
                            const pts = v => Fmt.num(v, 1) + "\u00a0pts"   // one decimal, like the card
                            const name = Fmt.dayLong(plan.dayTs(d)).split(" ")[0]
                            const Name = name.charAt(0).toUpperCase() + name.slice(1)
                            if (dc.past)
                                return Name + " : " + pts(d.actual_pts) + " consommés pour " + pts(d.budget_pts)
                                     + " prévus. Compteur en fin de journée : " + Fmt.pct(d.end_pct_expected) + "."
                            if (dc.today)
                                return "Aujourd'hui : " + pts(d.actual_pts) + " dépensés sur " + pts(dc.planned) + " prévus ce matin. Tu peux encore dépenser "
                                     + pts(plan.todayLeft) + " d'ici la fin de la journée en restant sur la cible ; le compteur serait alors à "
                                     + Fmt.pct(d.end_pct_budget) + "."
                            let s = Name + " : budget de " + pts(d.budget_pts)
                            if (dc.moved) s += " (" + pts(dc.planned) + " prévus ce matin)"
                            s += ". À ton rythme habituel tu en dépenserais " + pts(d.expected_pts)
                               + ". En suivant le plan, le compteur serait à " + Fmt.pct(d.end_pct_budget) + " en fin de journée."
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
                                text: dc.today ? "Aujourd'hui" : dc.dd.label
                                color: dc.today ? Theme.text : Theme.text2
                                font.pixelSize: Theme.fsSmall
                                font.weight: Font.DemiBold
                            }
                            Text {
                                anchors.right: parent.right
                                anchors.baseline: dayName.baseline
                                visible: dc.intense && dayName.implicitWidth + implicitWidth + 6 <= parent.width
                                text: "à fond"
                                color: Theme.opportunity
                                font.pixelSize: Theme.fsMicro
                                font.weight: Font.DemiBold
                            }
                        }
                        Text {
                            text: dc.away && !dc.past && !dc.today ? "Absent"
                                : Fmt.num(dc.today || dc.past ? dc.dd.actual_pts : dc.dd.budget_pts, 1) + " pts"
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
                            text: dc.past ? "budget " + Fmt.num(dc.dd.budget_pts, 1)
                                : dc.today ? "sur " + Fmt.num(dc.planned, 1) + " prévus"
                                : "soir \u2248 " + Fmt.pct(dc.dd.end_pct_budget)
                        }
                        Text {
                            width: parent.width
                            elide: Text.ElideRight
                            color: Theme.text3
                            font.pixelSize: Theme.fsMicro
                            visible: dc.today
                            text: "reste " + Fmt.num(plan.todayLeft, 1) + " pts"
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
                        text: dc.dd.status === "over" ? "au-dessus" : (dc.dd.status === "under" ? "en dessous" : "ok")
                        tone: dc.dd.status === "over" ? "warn" : (dc.dd.status === "under" ? "opportunity" : "ok")
                    }
                    Row {
                        id: modeRow
                        visible: !dc.past && plan.canSetModes
                        anchors.left: parent.left
                        anchors.bottom: parent.bottom
                        anchors.margins: 11
                        spacing: 6
                        ModeSwitch {
                            id: pushSw
                            icon: "bolt"
                            iconShown: dc.shown(modeRow.x + x + 10, modeRow.x + x + width - 10)
                            on: dc.intense
                            busy: plan.pendingDate.length > 0
                            tint: Theme.opportunity
                            tip: dc.intense ? "Jour « à fond ». Cliquer pour revenir à un jour normal."
                                            : "À fond : tu comptes pousser ce jour-là. Son budget grossit, celui des autres jours baisse."
                            onPicked: plan.setMode(dc.dd, dc.intense ? "normal" : "intense")
                        }
                        ModeSwitch {
                            id: awaySw
                            icon: "moon"
                            iconShown: dc.shown(modeRow.x + x + 10, modeRow.x + x + width - 10)
                            on: dc.away
                            busy: plan.pendingDate.length > 0
                            tint: Theme.text2
                            tip: dc.away ? "Jour « absent ». Cliquer pour revenir à un jour normal."
                                         : "Absent : tu ne seras pas là ce jour-là. Son budget va aux autres jours."
                            onPicked: plan.setMode(dc.dd, dc.away ? "normal" : "away")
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
        Text { text: "à fond"; color: Theme.text2; font.pixelSize: Theme.fsSmall; font.weight: Font.Medium; Layout.alignment: Qt.AlignTop }
        Icon { name: "moon"; size: 14; color: Theme.text2; Layout.alignment: Qt.AlignTop; Layout.topMargin: 1; Layout.leftMargin: 6 }
        Text { text: "absent"; color: Theme.text2; font.pixelSize: Theme.fsSmall; font.weight: Font.Medium; Layout.alignment: Qt.AlignTop }
        Text {
            text: "Dis quand tu veux pousser ou quand tu ne seras pas là : le budget des autres jours s'adapte."
            color: Theme.text3
            font.pixelSize: Theme.fsSmall
            wrapMode: Text.WordWrap
            Layout.fillWidth: true
            Layout.leftMargin: 6
        }
    }
}
