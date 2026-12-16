// Formatting of numbers, durations and dates, French (source language) or English (decimal comma, no-break spaces,
// "6 j 23 h", "jeu. 19 nov. à 21 h"), in the dashboard's time zone.
#pragma once

#include <QLocale>
#include <QObject>
#include <QTimeZone>
#include <QVariant>
#include <QtQml/qqmlregistration.h>

class QQmlEngine;
class QJSEngine;

class Fmt : public QObject
{
    Q_OBJECT
    QML_ELEMENT
    QML_SINGLETON
    Q_PROPERTY(QString language READ language NOTIFY languageChanged)

public:
    // No default argument on purpose: a default-constructible singleton is built by the QML engine
    // itself, ignoring create(), and the UI would format with a second, unconfigured instance.
    explicit Fmt(QObject *parent);

    static Fmt *instance();
    static Fmt *create(QQmlEngine *, QJSEngine *);

    void setTimeZone(const QString &iana);
    /// "fr" (default) or "en": locale of numbers and of day/month names.
    void setLanguage(const QString &lang);
    QString language() const { return m_lang; }

    /// "34 %", "34,5 %"; "—" for undefined values.
    Q_INVOKABLE QString pct(const QVariant &v, int decimals = 0) const;
    Q_INVOKABLE QString num(const QVariant &v, int decimals = 0) const;
    /// "+4,2" / "−4,2" with a real minus sign.
    Q_INVOKABLE QString signedNum(const QVariant &v, int decimals = 1) const;
    /// "4,2 pts" (1 decimal under 10, none above).
    Q_INVOKABLE QString pts(const QVariant &v) const;
    Q_INVOKABLE QString rate(const QVariant &v) const;   // "4,2 pts/h"
    Q_INVOKABLE QString usd(const QVariant &v) const;    // "1 234 $", "12,40 $"
    Q_INVOKABLE QString eur(const QVariant &v, int decimals = 0) const;  // "200 €"
    Q_INVOKABLE QString compact(const QVariant &v) const;  // "1,2 M", "35 k"
    Q_INVOKABLE QString bytes(const QVariant &v) const;    // "48,3 Mo"
    Q_INVOKABLE QString factor(const QVariant &v) const;   // "×1,6"
    /// "6 j 23 h", "3 h 20", "12 min".
    Q_INVOKABLE QString duration(const QVariant &seconds) const;
    /// Session-hours: "23 h", "1,5 h".
    Q_INVOKABLE QString hours(const QVariant &h) const;
    /// "dans 6 j 23 h" / "il y a 4 min" / "à l'instant".
    Q_INVOKABLE QString relative(const QVariant &ts, const QVariant &now) const;
    Q_INVOKABLE QString dateTime(const QVariant &ts) const;  // "jeu. 19 nov. à 21 h"
    Q_INVOKABLE QString day(const QVariant &ts) const;       // "jeu. 19 nov."
    Q_INVOKABLE QString dayLong(const QVariant &ts) const;   // "jeudi 19 novembre"
    Q_INVOKABLE QString weekday(const QVariant &ts) const;   // "jeu."
    Q_INVOKABLE QString dayNum(const QVariant &ts) const;    // "19"
    Q_INVOKABLE QString time(const QVariant &ts) const;      // "21 h", "21 h 30"
    Q_INVOKABLE QString date(const QVariant &ts) const;      // "19/11/2026"
    Q_INVOKABLE QString isoDate(const QVariant &ts) const;   // "2026-11-19"
    Q_INVOKABLE QString range(const QVariant &from, const QVariant &to) const;  // "12 – 19 nov."
    Q_INVOKABLE QString weekdayName(int index) const;        // 0 = lundi
    Q_INVOKABLE QString weekdayShort(int index) const;       // 0 = "lun."
    /// Local hour (0..23) of a timestamp.
    Q_INVOKABLE int localHour(const QVariant &ts) const;
    /// Timestamps of local midnights strictly inside (from, to).
    Q_INVOKABLE QVariantList dayStarts(const QVariant &from, const QVariant &to) const;
    /// Parses "jj/mm/aaaa" (or ISO) as local midnight; 0 when invalid.
    Q_INVOKABLE double parseDate(const QString &text) const;
    /// "Fable", "Opus", "Hors de cette machine"...
    Q_INVOKABLE QString family(const QString &f) const;
    /// "Fable · effort max" from "fable:max".
    Q_INVOKABLE QString mode(const QString &m) const;
    Q_INVOKABLE QString effort(const QString &e) const;
    Q_INVOKABLE QString entrypoint(const QString &e) const;
    Q_INVOKABLE QString regime(const QString &r) const;

signals:
    void languageChanged();

private:
    QDateTime local(const QVariant &ts) const;
    bool valid(const QVariant &v) const;
    QLocale m_loc;
    QString m_lang = QStringLiteral("fr");
    QTimeZone m_tz;
};
