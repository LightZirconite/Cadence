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

    title: qsTr("Réglages")
    subtitle: Backend.fixtureMode ? qsTr("Mode démonstration : les changements ne sont pas enregistrés") : qsTr("Enregistrés dans la configuration de Cadence")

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
            title: qsTr("Prévision")
            spacing: 18
            SettingRow {
                label: qsTr("Marge de sécurité")
                description: qsTr("Points gardés en réserve : la cible de la semaine est %1.").arg(Fmt.pct(100 - (pg.cfg.safety_margin_pts || 0)))
                Stepper {
                    value: pg.cfg.safety_margin_pts !== undefined ? pg.cfg.safety_margin_pts : 3
                    from: 0; to: 20; step: 1; suffix: qsTr("pts")
                    onModified: (v) => pg.set("safety_margin_pts", v)
                }
            }
            SettingRow {
                label: qsTr("Début de la journée")
                description: qsTr("Le travail de nuit compte pour la veille jusqu'à cette heure (budget du jour).")
                Stepper {
                    value: pg.cfg.day_start_hour !== undefined ? pg.cfg.day_start_hour : 4
                    from: 0; to: 12; step: 1; suffix: qsTr("h")
                    onModified: (v) => pg.set("day_start_hour", v)
                }
            }
            SettingRow {
                label: qsTr("Heures occupées en semaine")
                description: qsTr("Tes heures de cours ou de travail loin du clavier, pour reconnaître les semaines chargées.")
                Stepper {
                    implicitWidth: 112
                    value: pg.busy[0]; from: 0; to: pg.busy[1] - 1; step: 1; suffix: qsTr("h")
                    onModified: (v) => pg.set("busy_hours", [v, pg.busy[1]])
                }
                Text { text: qsTr("à"); color: Theme.text3; font.pixelSize: Theme.fsBody; anchors.verticalCenter: parent.verticalCenter }
                Stepper {
                    implicitWidth: 112
                    value: pg.busy[1]; from: pg.busy[0] + 1; to: 24; step: 1; suffix: qsTr("h")
                    onModified: (v) => pg.set("busy_hours", [pg.busy[0], v])
                }
            }
        }

        Card {
            Layout.fillWidth: true; Layout.fillHeight: true; Layout.alignment: Qt.AlignTop
            title: qsTr("Abonnement")
            spacing: 18
            SettingRow {
                label: qsTr("Plan")
                description: qsTr("Détecté depuis ton compte ; à corriger seulement s'il est faux.")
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
                    label: qsTr("Prix de %1").arg(pg.plans[modelData].label || modelData)
                    description: qsTr("Par mois, en euros.")
                    Field {
                        implicitWidth: 110
                        text: Fmt.num(pg.plans[parent.parent.modelData] ? pg.plans[parent.parent.modelData].price_eur : 0, 0)
                        horizontalAlignment: TextInput.AlignRight
                        validator: DoubleValidator { bottom: 0; top: 10000; decimals: 2; locale: Fmt.language === "en" ? "en_US" : "fr_FR" }
                        onEditingFinished: pg.set("plans." + parent.parent.modelData + ".price_eur", Number(Fmt.language === "en" ? text.replace(/,/g, "") : text.replace(",", ".").replace(/\s/g, "")))
                    }
                    Text { text: "€"; color: Theme.text3; font.pixelSize: Theme.fsBody; anchors.verticalCenter: parent.verticalCenter }
                }
            }
        }

        Card {
            Layout.fillWidth: true; Layout.fillHeight: true; Layout.alignment: Qt.AlignTop
            title: qsTr("Notifications")
            spacing: 16
            SettingRow {
                label: qsTr("Notifications")
                description: qsTr("Envoyées par le collecteur, même quand cette fenêtre est fermée.")
                Toggle { checked: pg.notify.enabled !== false; onToggled: (v) => pg.set("notify.enabled", v) }
            }
            Repeater {
                model: [
                    { k: "thresholds", l: qsTr("Seuils 80, 90, 95 et 100 %"), d: qsTr("Une fois par semaine et par seuil.") },
                    { k: "p_hit", l: qsTr("Risque d'être bloqué"), d: qsTr("Quand il y a plus d'une chance sur deux d'atteindre 100 % plus de 2 h avant le reset.") },
                    { k: "burst", l: qsTr("Consommation rapide"), d: qsTr("Plus de %1 en 10 minutes, avec la session responsable.").arg(Fmt.pts(pg.notify.burst_pts || 4)) },
                    { k: "reset_reminder", l: qsTr("Rappels avant le reset"), d: qsTr("24 h, 6 h et 2 h avant, s'il reste beaucoup à utiliser ; et quand un reset en réserve doit être utilisé ou va expirer.") },
                    { k: "reset_done", l: qsTr("Reset effectué"), d: qsTr("Quand le compteur repart de zéro : reset de la semaine, ou reset que tu as déclenché.") }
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
                label: qsTr("Seuil de consommation rapide")
                description: qsTr("Points du compteur hebdo en 10 minutes.")
                Stepper {
                    value: pg.notify.burst_pts || 4
                    from: 1; to: 20; step: 1; suffix: qsTr("pts")
                    onModified: (v) => pg.set("notify.burst_pts", v)
                }
            }
        }

        Card {
            Layout.fillWidth: true; Layout.fillHeight: true; Layout.alignment: Qt.AlignTop
            title: qsTr("Claude et fenêtre")
            spacing: 16
            SettingRow {
                label: qsTr("Informer Claude du quota")
                description: qsTr("Au début de chaque session, Claude reçoit une ligne : compteurs, prévision et mode conseillé. Il peut ainsi adapter ses agents.")
                Toggle { checked: pg.cfg.inform_claude !== false; onToggled: (v) => pg.set("inform_claude", v) }
            }
            SettingRow {
                label: qsTr("Fermer dans la zone de notification")
                description: Backend.trayAvailable ? qsTr("La fenêtre se cache au lieu de quitter ; l'icône reste à côté de l'horloge.")
                                                   : qsTr("Pas de zone de notification détectée : fermer quitte l'application.")
                Toggle { checked: Backend.closeToTray; onToggled: (v) => pg.set("gui.close_to_tray", v) }
            }
            SettingRow {
                label: qsTr("Thème")
                description: qsTr("« Système » suit le mode clair ou sombre de l'ordinateur, même quand il change pendant que Cadence est ouvert.")
                Segmented {
                    compact: true
                    model: [{ value: "system", label: qsTr("Système") }, { value: "light", label: qsTr("Clair") }, { value: "dark", label: qsTr("Sombre") }]
                    current: Backend.themeMode
                    onPicked: (v) => pg.set("gui.theme", v)
                }
            }
            SettingRow {
                label: qsTr("Fuseau horaire")
                description: qsTr("Pour les jours, les heures et le début de la journée.")
                Text { text: pg.cfg.tz || Backend.dashboard.tz || "—"; color: Theme.text; font.pixelSize: Theme.fsBody; font.weight: Font.Medium }
            }
        }
    }

    // ---------------------------------------------------------------- limit resets held
    Card {
        title: qsTr("Resets en réserve")
        subtitle: qsTr("Les resets que Claude t'offre : Cadence te dit quand les utiliser")
        info: qsTr("Claude offre parfois un reset à déclencher toi-même (dans Claude : Réglages > Utilisation, « Reset for free »). Un reset hebdomadaire remet tout le compteur à zéro ; un reset Fable rend seulement ce que tu as dépensé sur Fable. Claude ne dit pas à Cadence combien tu en as : déclare-les ici avec leur date d'expiration. Tu peux ensuite choisir le jour où tu comptes l'utiliser dans le plan de la semaine (écran Aujourd'hui) : Cadence calcule ce qu'il rapporte ce jour-là et adapte les budgets. Quand le compteur montre qu'un reset a été utilisé, Cadence le retire tout seul.")
        Skeleton { visible: held.loading && !held.data; implicitHeight: 60 }
        EmptyState {
            visible: !!held.data && (held.data.rows || []).length === 0
            icon: "refresh"
            text: qsTr("Aucun reset déclaré.")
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
                            text: hr.modelData.state === "used" ? qsTr("Utilisé %1").arg(Fmt.dateTime(hr.modelData.used_at))
                                : hr.modelData.state === "expired" ? qsTr("Expiré %1").arg(Fmt.dateTime(hr.modelData.expires_at))
                                : hr.advice.length ? hr.advice
                                : hr.modelData.expires_at ? qsTr("Expire %1").arg(Fmt.dateTime(hr.modelData.expires_at)) : qsTr("Sans date d'expiration connue")
                            color: Theme.text3; font.pixelSize: Theme.fsSmall; wrapMode: Text.WordWrap; Layout.fillWidth: true
                        }
                    }
                    Chip {
                        readonly property string day: hr.modelData.planned_day || ""
                        text: hr.usable && day.length ? qsTr("Prévu %1").arg(Fmt.day(new Date(day + "T12:00:00").getTime() / 1000))
                            : ({ available: qsTr("Disponible"), used: qsTr("Utilisé"), expired: qsTr("Expiré") })[hr.modelData.state] || hr.modelData.state
                        tone: hr.usable ? "opportunity" : ""
                        tip: hr.usable && day.length ? qsTr("Jour choisi dans le plan de la semaine (écran Aujourd'hui).") : ""
                    }
                    Button {
                        visible: hr.usable && !!hr.modelData.planned_day
                        icon: "x"; kind: "ghost"; compact: true; tip: qsTr("Ne plus le prévoir ce jour-là")
                        onClicked: pg.heldOp = Backend.call("reset-plan", { _: [hr.modelData.id], date: "none" })
                    }
                    Button {
                        visible: hr.usable
                        icon: "check"; kind: "ghost"; compact: true; tip: qsTr("Je l'ai utilisé")
                        onClicked: pg.heldOp = Backend.call("reset-use", { _: [hr.modelData.id] })
                    }
                    Button {
                        icon: "trash"; kind: "ghost"; compact: true; tip: qsTr("Retirer de la liste")
                        onClicked: pg.heldOp = Backend.call("reset-remove", { _: [hr.modelData.id] })
                    }
                }
            }
        }
        Rectangle { Layout.fillWidth: true; height: 1; color: Theme.border; Layout.topMargin: 4 }
        Text { text: qsTr("Déclarer un reset"); color: Theme.text2; font.pixelSize: Theme.fsSmall; font.weight: Font.Medium }
        Flow {
            Layout.fillWidth: true
            spacing: 10
            Segmented {
                id: heldKind
                model: [{ value: "weekly", label: qsTr("Hebdomadaire") }, { value: "fable", label: "Fable" }]
                current: "weekly"
            }
            Field { id: heldExpiry; implicitWidth: 190; placeholderText: qsTr("expire le jj/mm/aaaa") }
            Stepper { id: heldCount; implicitWidth: 112; value: 1; from: 1; to: 5; step: 1; suffix: ""; onModified: (v) => value = v }
            Button {
                text: qsTr("Ajouter")
                icon: "plus"
                kind: "primary"
                onClicked: {
                    const args = { kind: heldKind.current, count: heldCount.value }
                    if (heldExpiry.text.trim().length) {
                        const day = Fmt.parseDate(heldExpiry.text)
                        if (!day) { pg.heldError = qsTr("Date attendue au format jj/mm/aaaa (ou laisse vide si tu ne la connais pas)."); return }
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
        title: qsTr("Calendrier")
        subtitle: qsTr("Vacances et périodes chargées : la prévision n'a plus à les deviner")
        info: qsTr("Une période déclarée force le type de semaine. « Vacances » = plus de temps pour Claude, « Cours » = journées prises, « Absence » = presque aucun usage.")
        Skeleton { visible: cal.loading && !cal.data; implicitHeight: 60 }
        EmptyState {
            visible: !!cal.data && (cal.data.rows || []).length === 0
            icon: "calendar"
            text: qsTr("Aucune période déclarée.")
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
                        Text { text: qsTr("du %1 au %2").arg(Fmt.day(cr.modelData.start_ts)).arg(Fmt.day(cr.modelData.end_ts - 1)); color: Theme.text3; font.pixelSize: Theme.fsSmall; elide: Text.ElideRight; Layout.fillWidth: true }
                    }
                    Chip {
                        text: ({ free: qsTr("Vacances"), busy: qsTr("Cours"), away: qsTr("Absence") })[cr.modelData.regime] || cr.modelData.regime
                        tone: cr.modelData.regime === "free" ? "opportunity" : ""
                    }
                    Button {
                        icon: "trash"; kind: "ghost"; compact: true; tip: qsTr("Retirer cette période")
                        onClicked: pg.calOp = Backend.call("calendar-remove", { _: [cr.modelData.id] })
                    }
                }
            }
        }
        Rectangle { Layout.fillWidth: true; height: 1; color: Theme.border; Layout.topMargin: 4 }
        Text { text: qsTr("Ajouter une période"); color: Theme.text2; font.pixelSize: Theme.fsSmall; font.weight: Font.Medium }
        Flow {
            Layout.fillWidth: true
            spacing: 10
            Field { id: calFrom; implicitWidth: 150; placeholderText: qsTr("du jj/mm/aaaa") }
            Field { id: calTo; implicitWidth: 150; placeholderText: qsTr("au jj/mm/aaaa") }
            Segmented {
                id: calRegime
                model: [{ value: "free", label: qsTr("Vacances") }, { value: "busy", label: qsTr("Cours") }, { value: "away", label: qsTr("Absence") }]
                current: "free"
            }
            Field { id: calLabel; implicitWidth: 170; placeholderText: qsTr("Nom (facultatif)") }
            Button {
                text: qsTr("Ajouter")
                icon: "plus"
                kind: "primary"
                onClicked: {
                    const a = Fmt.parseDate(calFrom.text), b = Fmt.parseDate(calTo.text)
                    if (!a || !b) { pg.calError = qsTr("Dates attendues au format jj/mm/aaaa."); return }
                    if (b < a) { pg.calError = qsTr("La fin doit suivre le début."); return }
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
        title: qsTr("Données")
        subtitle: qsTr("État du collecteur, des sources et de la précision des prévisions")
        header: [
            Button { text: qsTr("Revérifier"); icon: "refresh"; compact: true; onClicked: doctor.run() }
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
            Text { text: qsTr("Précision des prévisions"); color: Theme.text; font.pixelSize: Theme.fsBody; font.weight: Font.DemiBold; Layout.fillWidth: true }
            Chip {
                visible: !!(pg.eng.accuracy && pg.eng.accuracy.skill_vs_linear)
                text: pg.eng.accuracy ? qsTr("%1 mieux qu'une règle de trois").arg(Fmt.factor(pg.eng.accuracy.skill_vs_linear)) : ""
                tone: pg.eng.accuracy && pg.eng.accuracy.skill_vs_linear > 1 ? "ok" : "warn"
                tip: qsTr("Erreur d'une simple règle de trois divisée par l'erreur de la prévision, à 72 h. Au-dessus de 1, la prévision fait mieux.")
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
                model: pg.medium ? [qsTr("Après"), qsTr("Erreur moyenne"), qsTr("Biais"), qsTr("Dans la fourchette"), qsTr("Règle de trois")] : [qsTr("Après"), qsTr("Erreur"), qsTr("Fourchette")]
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
            text: qsTr("« Dans la fourchette » : part des semaines dont la fin est tombée entre les deux bornes ; l'objectif est 80 %.")
            color: Theme.text3; font.pixelSize: Theme.fsSmall; wrapMode: Text.WordWrap; Layout.fillWidth: true
        }

        Rectangle { Layout.fillWidth: true; height: 1; color: Theme.border; Layout.topMargin: 6 }
        RowLayout {
            Layout.fillWidth: true
            spacing: 16
            ColumnLayout {
                spacing: 3
                Layout.fillWidth: true
                Text { text: qsTr("Base de données"); color: Theme.text; font.pixelSize: Theme.fsBody; font.weight: Font.DemiBold }
                Text {
                    text: qsTr("%1 · %2 requêtes · %3 sessions").arg(Fmt.bytes(pg.collector.db_bytes)).arg(Fmt.num(pg.collector.events_total)).arg(Fmt.num(pg.collector.sessions_total))
                          + (pg.collector.first_event_ts ? qsTr(" · depuis le %1").arg(Fmt.date(pg.collector.first_event_ts)) : "")
                    color: Theme.text2; font.pixelSize: Theme.fsSmall; wrapMode: Text.WordWrap; Layout.fillWidth: true
                }
                Text { text: qsTr("Rien ne quitte cet ordinateur : ni texte des conversations, ni identifiants."); color: Theme.text3; font.pixelSize: Theme.fsSmall; wrapMode: Text.WordWrap; Layout.fillWidth: true }
            }
            Button { text: qsTr("Exporter (CSV)"); icon: "download"; onClicked: Backend.exportData() }
        }
        Text {
            text: qsTr("Cadence %1").arg(Backend.version) + (Backend.fixtureMode ? qsTr(" · démonstration") : "")
            color: Theme.text3; font.pixelSize: Theme.fsMicro
        }
    }
    Item { implicitHeight: 4 }
}
