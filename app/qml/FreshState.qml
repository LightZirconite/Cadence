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
    readonly property string label: !Backend.hasData ? (Backend.loading ? "Chargement…" : "Pas de données")
                                  : Backend.refreshing ? "Mise à jour…"
                                  : Backend.stale ? "Collecteur arrêté"
                                  : quotaAge > 3 * 3600 ? "Mesure ancienne"
                                  : "À jour"
    readonly property string detail: {
        if (!Backend.hasData) return Backend.fixtureMode ? "démonstration" : ""
        let s = quotaAge >= 0 ? Fmt.relative(c.last_quota_ts, Backend.now) : "aucune mesure du quota"
        if (Backend.fixtureMode) s += " · démo"
        return s
    }
    readonly property string explanation: {
        if (!Backend.hasData) return "Aucune donnée pour l'instant."
        let s = "Dernière mesure du quota : " + (c.last_quota_ts ? Fmt.dateTime(c.last_quota_ts) : "aucune") + ".\n"
        s += "Calcul : " + Fmt.relative(d.generated_at, Backend.now) + "."
        if (Backend.stale) s += "\nLe collecteur ne tourne pas : les chiffres ne bougent plus."
        return s
    }
}
