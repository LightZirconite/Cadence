pragma Singleton
import QtQuick
import Cadence

// How fresh the figures are, in words, for the rail, the header dot and tooltips.
QtObject {
    readonly property var d: Backend.dashboard
    readonly property var c: d.collector || ({})
    readonly property real quotaAge: c.last_quota_ts ? Backend.now - c.last_quota_ts : -1
    readonly property string tone: !Backend.hasData ? "info"
                                 : Backend.stale ? "warn"
                                 : (quotaAge > 3 * 3600 ? "warn" : "ok")
    readonly property string label: !Backend.hasData ? (Backend.loading ? qsTr("Chargement…") : qsTr("Pas de données"))
                                  : Backend.refreshing ? qsTr("Mise à jour…")
                                  : Backend.stale ? qsTr("Collecteur arrêté")
                                  : quotaAge > 3 * 3600 ? qsTr("Mesure ancienne")
                                  : qsTr("À jour")
    readonly property string detail: {
        if (!Backend.hasData) return Backend.fixtureMode ? qsTr("démonstration") : ""
        let s = quotaAge >= 0 ? Fmt.relative(c.last_quota_ts, Backend.now) : qsTr("aucune mesure du quota")
        if (Backend.fixtureMode) s += qsTr(" · démo")
        return s
    }
    readonly property string explanation: {
        if (!Backend.hasData) return qsTr("Aucune donnée pour l'instant.")
        let s = qsTr("Dernière mesure du quota : %1.").arg(c.last_quota_ts ? Fmt.dateTime(c.last_quota_ts) : qsTr("aucune")) + "\n"
        s += qsTr("Calcul : %1.").arg(Fmt.relative(d.generated_at, Backend.now))
        if (Backend.stale) s += "\n" + qsTr("Le collecteur ne tourne pas : les chiffres ne bougent plus.")
        return s
    }
}
