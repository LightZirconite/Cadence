pragma ComponentBehavior: Bound
import QtQuick
import QtQuick.Layouts
import Cadence

// "Réglages": every setting goes through `cld api config-set` / `calendar-*` / `reset-*`.
Page {
    id: pg
    readonly property var cfg: Backend.config || ({})
    readonly property var notify: cfg.notify || ({})
    readonly property var busy: cfg.busy_hours || [8, 17]
    readonly property var eng: (Backend.dashboard.engine || {})
    readonly property var collector: Backend.dashboard.collector || ({})
    readonly property var plans: cfg.plans || ({})
    readonly property var planIds: Object.keys(plans).sort((a, b) => (plans[a].price_eur || 0) - (plans[b].price_eur || 0))

    title: "Réglages"
    subtitle: Backend.fixtureMode ? "Mode démonstration : les changements ne sont pas enregistrés" : "Enregistrés dans la configuration de Cadence"

    ApiQuery { id: doctor; method: "doctor"; followDashboard: false }
    ApiQuery { id: cal; method: "calendar-list"; followDashboard: false }
    // Limit resets held: the list follows the dashboard (Cadence removes one by itself when
    // the meter shows it was used).
    ApiQuery { id: held; method: "reset-list" }
    Connections {
        target: Backend
        function onResult(id, data) {
            if (id === pg.calOp) { cal.data = data; pg.calOp = -1 }
            // the advice depends on the resets held: recompute once the change is stored
            if (id === pg.heldOp) { held.data = data; pg.heldOp = -1; if (!Backend.fixtureMode) Backend.refresh() }
        }
        function onFailed(id, msg) {
            if (id === pg.calOp) { pg.calError = msg; pg.calOp = -1 }
            if (id === pg.heldOp) { pg.heldError = msg; pg.heldOp = -1 }
        }
    }
    property int calOp: -1
    property string calError: ""
    property int heldOp: -1
    property string heldError: ""
    /// What the engine says about a held reset (by id): its advice of the moment.
    function heldAdvice(id) {
        const g = ((pg.eng.resets || {}).grants || []).find(x => x.id === id)
        return g ? g.advice : ""
    }

    function set(key, value) { Backend.setConfig(key, value) }

    GridLayout {
        columns: pg.wide ? 2 : 1
        columnSpacing: Theme.gap
        rowSpacing: Theme.gap
        Layout.fillWidth: true

        Card {
            Layout.fillWidth: true; Layout.fillHeight: true; Layout.alignment: Qt.AlignTop
            title: "Prévision"
            spacing: 18
            SettingRow {
                label: "Marge de sécurité"
                description: "Points gardés en réserve : la cible de la semaine est " + Fmt.pct(100 - (pg.cfg.safety_margin_pts || 0)) + "."
                Stepper {
                    value: pg.cfg.safety_margin_pts !== undefined ? pg.cfg.safety_margin_pts : 3
                    from: 0; to: 20; step: 1; suffix: "pts"
                    onModified: (v) => pg.set("safety_margin_pts", v)
                }
            }
            SettingRow {
                label: "Début de la journée"
                description: "Le travail de nuit compte pour la veille jusqu'à cette heure (budget du jour)."
                Stepper {
                    value: pg.cfg.day_start_hour !== undefined ? pg.cfg.day_start_hour : 4
                    from: 0; to: 12; step: 1; suffix: "h"
                    onModified: (v) => pg.set("day_start_hour", v)
                }
            }
            SettingRow {
                label: "Heures occupées en semaine"
                description: "Tes heures de cours ou de travail loin du clavier, pour reconnaître les semaines chargées."
                Stepper {
                    implicitWidth: 112
                    value: pg.busy[0]; from: 0; to: pg.busy[1] - 1; step: 1; suffix: "h"
                    onModified: (v) => pg.set("busy_hours", [v, pg.busy[1]])
                }
                Text { text: "à"; color: Theme.text3; font.pixelSize: Theme.fsBody; anchors.verticalCenter: parent.verticalCenter }
                Stepper {
                    implicitWidth: 112
                    value: pg.busy[1]; from: pg.busy[0] + 1; to: 24; step: 1; suffix: "h"
                    onModified: (v) => pg.set("busy_hours", [pg.busy[0], v])
                }
            }
        }

        Card {
            Layout.fillWidth: true; Layout.fillHeight: true; Layout.alignment: Qt.AlignTop
            title: "Abonnement"
            spacing: 18
            SettingRow {
                label: "Plan"
                description: "Détecté depuis ton compte ; à corriger seulement s'il est faux."
                Segmented {
                    model: pg.planIds.map(id => ({ value: id, label: pg.plans[id].label || id }))
                    // An empty plan in the config means "detected": show the account's plan.
                    current: pg.cfg.plan || (Backend.dashboard.account ? Backend.dashboard.account.plan_id : "")
                    onPicked: (v) => pg.set("plan", v)
                }
            }
            Repeater {
                model: pg.planIds
                delegate: SettingRow {
                    required property var modelData
                    label: "Prix de " + (pg.plans[modelData].label || modelData)
                    description: "Par mois, en euros."
                    Field {
                        implicitWidth: 110
                        text: Fmt.num(pg.plans[parent.parent.modelData] ? pg.plans[parent.parent.modelData].price_eur : 0, 0)
                        horizontalAlignment: TextInput.AlignRight
                        validator: DoubleValidator { bottom: 0; top: 10000; decimals: 2; locale: "fr_FR" }
                        onEditingFinished: pg.set("plans." + parent.parent.modelData + ".price_eur", Number(text.replace(",", ".").replace(/\s/g, "")))
                    }
                    Text { text: "€"; color: Theme.text3; font.pixelSize: Theme.fsBody; anchors.verticalCenter: parent.verticalCenter }
                }
            }
        }

        Card {
            Layout.fillWidth: true; Layout.fillHeight: true; Layout.alignment: Qt.AlignTop
            title: "Notifications"
            spacing: 16
            SettingRow {
                label: "Notifications"
                description: "Envoyées par le collecteur, même quand cette fenêtre est fermée."
                Toggle { checked: pg.notify.enabled !== false; onToggled: (v) => pg.set("notify.enabled", v) }
            }
            Repeater {
                model: [
                    { k: "thresholds", l: "Seuils 80, 90, 95 et 100 %", d: "Une fois par semaine et par seuil." },
                    { k: "p_hit", l: "Risque de toucher la limite", d: "Quand la prévision passe au-dessus d'une chance sur deux." },
                    { k: "burst", l: "Consommation rapide", d: "Plus de " + Fmt.pts(pg.notify.burst_pts || 4) + " en 10 minutes, avec la session responsable." },
                    { k: "reset_reminder", l: "Rappels avant le reset", d: "24 h, 6 h et 2 h avant, s'il reste beaucoup à utiliser ; et quand un reset en réserve doit être utilisé ou va expirer." },
                    { k: "reset_done", l: "Reset effectué", d: "Quand le compteur repart de zéro : reset de la semaine, ou reset que tu as déclenché." }
                ]
                delegate: SettingRow {
                    required property var modelData
                    opacity: pg.notify.enabled === false ? 0.45 : 1
                    label: modelData.l
                    description: modelData.d
                    Toggle {
                        checked: pg.notify[parent.parent.modelData.k] !== false
                        onToggled: (v) => pg.set("notify." + parent.parent.modelData.k, v)
                    }
                }
            }
            SettingRow {
                opacity: pg.notify.enabled === false ? 0.45 : 1
                label: "Seuil de consommation rapide"
                description: "Points du compteur hebdo en 10 minutes."
                Stepper {
                    value: pg.notify.burst_pts || 4
                    from: 1; to: 20; step: 1; suffix: "pts"
                    onModified: (v) => pg.set("notify.burst_pts", v)
                }
            }
        }

        Card {
            Layout.fillWidth: true; Layout.fillHeight: true; Layout.alignment: Qt.AlignTop
            title: "Claude et fenêtre"
            spacing: 16
            SettingRow {
                label: "Informer Claude du quota"
                description: "Au début de chaque session, Claude reçoit une ligne : compteurs, prévision et mode conseillé. Il peut ainsi adapter ses agents."
                Toggle { checked: pg.cfg.inform_claude !== false; onToggled: (v) => pg.set("inform_claude", v) }
            }
            SettingRow {
                label: "Fermer dans la zone de notification"
                description: Backend.trayAvailable ? "La fenêtre se cache au lieu de quitter ; l'icône reste à côté de l'horloge."
                                                   : "Pas de zone de notification détectée : fermer quitte l'application."
                Toggle { checked: Backend.closeToTray; onToggled: (v) => pg.set("gui.close_to_tray", v) }
            }
            SettingRow {
                label: "Fuseau horaire"
                description: "Pour les jours, les heures et le début de la journée."
                Text { text: pg.cfg.tz || Backend.dashboard.tz || "—"; color: Theme.text; font.pixelSize: Theme.fsBody; font.weight: Font.Medium }
            }
        }
    }

    // ---------------------------------------------------------------- limit resets held
    Card {
        title: "Resets en réserve"
        subtitle: "Les resets que Claude t'offre : Cadence te dit quand les utiliser"
        info: "Claude offre parfois un reset à déclencher toi-même (dans Claude : Réglages > Utilisation, « Reset for free »). Un reset hebdomadaire remet tout le compteur à zéro ; un reset Fable rend seulement ce que tu as dépensé sur Fable. Claude ne dit pas à Cadence combien tu en as : déclare-les ici avec leur date d'expiration. Tu peux ensuite choisir le jour où tu comptes l'utiliser dans le plan de la semaine (écran Aujourd'hui) : Cadence calcule ce qu'il rapporte ce jour-là et adapte les budgets. Quand le compteur montre qu'un reset a été utilisé, Cadence le retire tout seul."
        Skeleton { visible: held.loading && !held.data; implicitHeight: 60 }
        EmptyState {
            visible: !!held.data && (held.data.rows || []).length === 0
            icon: "refresh"
            text: "Aucun reset déclaré."
        }
        Repeater {
            model: held.data ? held.data.rows || [] : []
            delegate: Rectangle {
                id: hr
                required property var modelData
                readonly property bool usable: modelData.state === "available"
                readonly property string advice: usable ? pg.heldAdvice(modelData.id) : ""
                Layout.fillWidth: true
                implicitHeight: Math.max(52, hrCol.implicitHeight + 16)
                radius: 10
                color: Theme.surface2
                opacity: usable ? 1 : 0.6
                RowLayout {
                    anchors.fill: parent
                    anchors.leftMargin: 14
                    anchors.rightMargin: 8
                    spacing: 12
                    Icon { name: "refresh"; size: 18; color: Theme.text3 }
                    ColumnLayout {
                        id: hrCol
                        spacing: 2
                        Layout.fillWidth: true
                        Text { text: hr.modelData.label; color: Theme.text; font.pixelSize: Theme.fsBody; font.weight: Font.Medium; elide: Text.ElideRight; Layout.fillWidth: true }
                        Text {
                            text: hr.modelData.state === "used" ? "Utilisé " + Fmt.dateTime(hr.modelData.used_at)
                                : hr.modelData.state === "expired" ? "Expiré " + Fmt.dateTime(hr.modelData.expires_at)
                                : hr.advice.length ? hr.advice
                                : hr.modelData.expires_at ? "Expire " + Fmt.dateTime(hr.modelData.expires_at) : "Sans date d'expiration connue"
                            color: Theme.text3; font.pixelSize: Theme.fsSmall; wrapMode: Text.WordWrap; Layout.fillWidth: true
                        }
                    }
                    Chip {
                        readonly property string day: hr.modelData.planned_day || ""
                        text: hr.usable && day.length ? "Prévu " + Fmt.day(new Date(day + "T12:00:00").getTime() / 1000)
                            : ({ available: "Disponible", used: "Utilisé", expired: "Expiré" })[hr.modelData.state] || hr.modelData.state
                        tone: hr.usable ? "opportunity" : ""
                        tip: hr.usable && day.length ? "Jour choisi dans le plan de la semaine (écran Aujourd'hui)." : ""
                    }
                    Button {
                        visible: hr.usable && !!hr.modelData.planned_day
                        icon: "x"; kind: "ghost"; compact: true; tip: "Ne plus le prévoir ce jour-là"
                        onClicked: pg.heldOp = Backend.call("reset-plan", { _: [hr.modelData.id], date: "none" })
                    }
                    Button {
                        visible: hr.usable
                        icon: "check"; kind: "ghost"; compact: true; tip: "Je l'ai utilisé"
                        onClicked: pg.heldOp = Backend.call("reset-use", { _: [hr.modelData.id] })
                    }
                    Button {
                        icon: "trash"; kind: "ghost"; compact: true; tip: "Retirer de la liste"
                        onClicked: pg.heldOp = Backend.call("reset-remove", { _: [hr.modelData.id] })
                    }
                }
            }
        }
        Rectangle { Layout.fillWidth: true; height: 1; color: Theme.border; Layout.topMargin: 4 }
        Text { text: "Déclarer un reset"; color: Theme.text2; font.pixelSize: Theme.fsSmall; font.weight: Font.Medium }
        Flow {
            Layout.fillWidth: true
            spacing: 10
            Segmented {
                id: heldKind
                model: [{ value: "weekly", label: "Hebdomadaire" }, { value: "fable", label: "Fable" }]
                current: "weekly"
            }
            Field { id: heldExpiry; implicitWidth: 190; placeholderText: "expire le jj/mm/aaaa" }
            Stepper { id: heldCount; implicitWidth: 112; value: 1; from: 1; to: 5; step: 1; suffix: ""; onModified: (v) => value = v }
            Button {
                text: "Ajouter"
                icon: "plus"
                kind: "primary"
                onClicked: {
                    const args = { kind: heldKind.current, count: heldCount.value }
                    if (heldExpiry.text.trim().length) {
                        const day = Fmt.parseDate(heldExpiry.text)
                        if (!day) { pg.heldError = "Date attendue au format jj/mm/aaaa (ou laisse vide si tu ne la connais pas)."; return }
                        // until the end of that day
                        args.expires = String(Math.round(day) + 86399)
                    }
                    pg.heldError = ""
                    pg.heldOp = Backend.call("reset-add", args)
                    heldExpiry.text = ""
                    heldCount.value = 1
                }
            }
        }
        Text { visible: pg.heldError.length > 0; text: pg.heldError; color: Theme.danger; font.pixelSize: Theme.fsSmall; wrapMode: Text.WordWrap; Layout.fillWidth: true }
    }

    // ---------------------------------------------------------------- calendar
    Card {
        title: "Calendrier"
        subtitle: "Vacances et périodes chargées : la prévision n'a plus à les deviner"
        info: "Une période déclarée force le type de semaine. « Vacances » = plus de temps pour Claude, « Cours » = journées prises, « Absence » = presque aucun usage."
        Skeleton { visible: cal.loading && !cal.data; implicitHeight: 60 }
        EmptyState {
            visible: !!cal.data && (cal.data.rows || []).length === 0
            icon: "calendar"
            text: "Aucune période déclarée."
        }
        Repeater {
            model: cal.data ? cal.data.rows || [] : []
            delegate: Rectangle {
                id: cr
                required property var modelData
                Layout.fillWidth: true
                implicitHeight: 48
                radius: 10
                color: Theme.surface2
                RowLayout {
                    anchors.fill: parent
                    anchors.leftMargin: 14
                    anchors.rightMargin: 8
                    spacing: 12
                    Icon { name: "calendar"; size: 18; color: Theme.text3 }
                    ColumnLayout {
                        spacing: 1
                        Layout.fillWidth: true
                        Text { text: cr.modelData.label || Fmt.regime(cr.modelData.regime); color: Theme.text; font.pixelSize: Theme.fsBody; font.weight: Font.Medium; elide: Text.ElideRight; Layout.fillWidth: true }
                        Text { text: "du " + Fmt.day(cr.modelData.start_ts) + " au " + Fmt.day(cr.modelData.end_ts - 1); color: Theme.text3; font.pixelSize: Theme.fsSmall; elide: Text.ElideRight; Layout.fillWidth: true }
                    }
                    Chip {
                        text: ({ free: "Vacances", busy: "Cours", away: "Absence" })[cr.modelData.regime] || cr.modelData.regime
                        tone: cr.modelData.regime === "free" ? "opportunity" : ""
                    }
                    Button {
                        icon: "trash"; kind: "ghost"; compact: true; tip: "Retirer cette période"
                        onClicked: pg.calOp = Backend.call("calendar-remove", { _: [cr.modelData.id] })
                    }
                }
            }
        }
        Rectangle { Layout.fillWidth: true; height: 1; color: Theme.border; Layout.topMargin: 4 }
        Text { text: "Ajouter une période"; color: Theme.text2; font.pixelSize: Theme.fsSmall; font.weight: Font.Medium }
        Flow {
            Layout.fillWidth: true
            spacing: 10
            Field { id: calFrom; implicitWidth: 130; placeholderText: "du jj/mm/aaaa" }
            Field { id: calTo; implicitWidth: 130; placeholderText: "au jj/mm/aaaa" }
            Segmented {
                id: calRegime
                model: [{ value: "free", label: "Vacances" }, { value: "busy", label: "Cours" }, { value: "away", label: "Absence" }]
                current: "free"
            }
            Field { id: calLabel; implicitWidth: 170; placeholderText: "Nom (facultatif)" }
            Button {
                text: "Ajouter"
                icon: "plus"
                kind: "primary"
                onClicked: {
                    const a = Fmt.parseDate(calFrom.text), b = Fmt.parseDate(calTo.text)
                    if (!a || !b) { pg.calError = "Dates attendues au format jj/mm/aaaa."; return }
                    if (b < a) { pg.calError = "La fin doit suivre le début."; return }
                    pg.calError = ""
                    pg.calOp = Backend.call("calendar-add", { from: a, to: b + 86400, regime: calRegime.current, label: calLabel.text })
                    calFrom.text = ""; calTo.text = ""; calLabel.text = ""
                }
            }
        }
        Text { visible: pg.calError.length > 0; text: pg.calError; color: Theme.danger; font.pixelSize: Theme.fsSmall }
    }

    // ---------------------------------------------------------------- data
    Card {
        title: "Données"
        subtitle: "État du collecteur, des sources et de la précision des prévisions"
        header: [
            Button { text: "Revérifier"; icon: "refresh"; compact: true; onClicked: doctor.run() }
        ]
        Skeleton { visible: doctor.loading && !doctor.data; implicitHeight: 100 }
        Text { visible: doctor.error.length > 0; text: doctor.error; color: Theme.danger; font.pixelSize: Theme.fsSmall; wrapMode: Text.WordWrap; Layout.fillWidth: true }
        GridLayout {
            columns: pg.wide ? 2 : 1
            columnSpacing: 12
            rowSpacing: 8
            Layout.fillWidth: true
            Repeater {
                model: doctor.data ? doctor.data.checks || [] : []
                delegate: Rectangle {
                    id: ck
                    required property var modelData
                    Layout.fillWidth: true
                    implicitHeight: ckCol.implicitHeight + 20
                    radius: 10
                    color: modelData.ok ? Theme.surface2 : Theme.toneSoft("warn", 0.1)
                    border.width: modelData.ok ? 0 : 1
                    border.color: Theme.alpha(Theme.warn, 0.3)
                    RowLayout {
                        id: ckCol
                        anchors.left: parent.left; anchors.right: parent.right
                        anchors.verticalCenter: parent.verticalCenter
                        anchors.leftMargin: 12; anchors.rightMargin: 12
                        spacing: 10
                        Icon { name: ck.modelData.ok ? "checkCircle" : "alert"; size: 18; color: ck.modelData.ok ? Theme.ok : Theme.warn; Layout.alignment: Qt.AlignTop }
                        ColumnLayout {
                            spacing: 2
                            Layout.fillWidth: true
                            Text { text: ck.modelData.title; color: Theme.text; font.pixelSize: Theme.fsBody; font.weight: Font.Medium; Layout.fillWidth: true; elide: Text.ElideRight }
                            Text { text: ck.modelData.detail || ""; color: Theme.text2; font.pixelSize: Theme.fsSmall; wrapMode: Text.WordWrap; Layout.fillWidth: true }
                            Text {
                                visible: !!ck.modelData.fix
                                text: ck.modelData.fix || ""
                                color: Theme.text
                                font.family: "JetBrainsMono Nerd Font"
                                font.pixelSize: Theme.fsSmall
                                wrapMode: Text.WrapAnywhere
                                Layout.fillWidth: true
                            }
                        }
                    }
                }
            }
        }

        Rectangle { Layout.fillWidth: true; height: 1; color: Theme.border; Layout.topMargin: 6 }
        RowLayout {
            Layout.fillWidth: true
            spacing: 8
            Text { text: "Précision des prévisions"; color: Theme.text; font.pixelSize: Theme.fsBody; font.weight: Font.DemiBold; Layout.fillWidth: true }
            Chip {
                visible: !!(pg.eng.accuracy && pg.eng.accuracy.skill_vs_linear)
                text: pg.eng.accuracy ? Fmt.factor(pg.eng.accuracy.skill_vs_linear) + " mieux qu'une règle de trois" : ""
                tone: pg.eng.accuracy && pg.eng.accuracy.skill_vs_linear > 1 ? "ok" : "warn"
                tip: "Erreur d'une simple règle de trois divisée par l'erreur de la prévision, à 72 h. Au-dessus de 1, la prévision fait mieux."
            }
        }
        Text {
            text: (pg.eng.accuracy || {}).note || ""
            visible: text.length > 0
            color: Theme.text3; font.pixelSize: Theme.fsSmall; wrapMode: Text.WordWrap; Layout.fillWidth: true
        }
        GridLayout {
            visible: ((pg.eng.accuracy || {}).rows || []).length > 0
            columns: pg.medium ? 5 : 3
            columnSpacing: 12
            rowSpacing: 6
            Layout.fillWidth: true
            Repeater {
                model: pg.medium ? ["Après", "Erreur moyenne", "Biais", "Dans la fourchette", "Règle de trois"] : ["Après", "Erreur", "Fourchette"]
                Text {
                    required property var modelData
                    required property int index
                    text: modelData
                    color: Theme.text3; font.pixelSize: Theme.fsMicro; font.weight: Font.Medium
                    horizontalAlignment: index === 0 ? Text.AlignLeft : Text.AlignRight
                    Layout.fillWidth: true
                }
            }
            Repeater {
                model: {
                    const out = []
                    for (const r of ((pg.eng.accuracy || {}).rows || [])) {
                        const cells = [Fmt.duration(r.offset_h * 3600), "± " + Fmt.pts(r.mae)]
                        if (pg.medium) cells.push(Fmt.signedNum(r.bias, 1))
                        cells.push(Fmt.pct(r.coverage_80 * 100))
                        if (pg.medium) cells.push("± " + Fmt.pts(r.mae_linear))
                        for (let i = 0; i < cells.length; i++) out.push({ t: cells[i], first: i === 0, warn: i === (pg.medium ? 3 : 2) && Math.abs(r.coverage_80 - 0.8) > 0.12 })
                    }
                    return out
                }
                delegate: Text {
                    required property var modelData
                    text: modelData.t
                    color: modelData.first ? Theme.text2 : (modelData.warn ? Theme.warn : Theme.text)
                    font.pixelSize: Theme.fsSmall
                    horizontalAlignment: modelData.first ? Text.AlignLeft : Text.AlignRight
                    Layout.fillWidth: true
                }
            }
        }
        Text {
            visible: ((pg.eng.accuracy || {}).rows || []).length > 0
            text: "« Dans la fourchette » : part des semaines dont la fin est tombée entre les deux bornes ; l'objectif est 80 %."
            color: Theme.text3; font.pixelSize: Theme.fsSmall; wrapMode: Text.WordWrap; Layout.fillWidth: true
        }

        Rectangle { Layout.fillWidth: true; height: 1; color: Theme.border; Layout.topMargin: 6 }
        RowLayout {
            Layout.fillWidth: true
            spacing: 16
            ColumnLayout {
                spacing: 3
                Layout.fillWidth: true
                Text { text: "Base de données"; color: Theme.text; font.pixelSize: Theme.fsBody; font.weight: Font.DemiBold }
                Text {
                    text: Fmt.bytes(pg.collector.db_bytes) + " · " + Fmt.num(pg.collector.events_total) + " requêtes · " + Fmt.num(pg.collector.sessions_total) + " sessions"
                          + (pg.collector.first_event_ts ? " · depuis le " + Fmt.date(pg.collector.first_event_ts) : "")
                    color: Theme.text2; font.pixelSize: Theme.fsSmall; wrapMode: Text.WordWrap; Layout.fillWidth: true
                }
                Text { text: "Rien ne quitte cet ordinateur : ni texte des conversations, ni identifiants."; color: Theme.text3; font.pixelSize: Theme.fsSmall; wrapMode: Text.WordWrap; Layout.fillWidth: true }
            }
            Button { text: "Exporter (CSV)"; icon: "download"; onClicked: Backend.exportData() }
        }
        Text {
            text: "Cadence " + Backend.version + (Backend.fixtureMode ? " · démonstration" : "")
            color: Theme.text3; font.pixelSize: Theme.fsMicro
        }
    }
    Item { implicitHeight: 4 }
}
