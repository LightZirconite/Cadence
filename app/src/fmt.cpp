#include "fmt.h"

#include <QDateTime>
#include <QQmlEngine>
#include <QHash>
#include <algorithm>
#include <cmath>

namespace {
const QString NB = QStringLiteral(" ");    // no-break space (units)
const QString NNB = QStringLiteral(" ");   // narrow no-break space (before %)
const QString DASH = QStringLiteral("—");
Fmt *g_fmt = nullptr;
} // namespace

Fmt::Fmt(QObject *parent)
    : QObject(parent), m_loc(QLocale::French, QLocale::France), m_tz(QTimeZone::systemTimeZone())
{
    m_loc.setNumberOptions(QLocale::DefaultNumberOptions);
    g_fmt = this;
}

Fmt *Fmt::instance() { return g_fmt; }

void Fmt::setLanguage(const QString &lang)
{
    const bool en = lang == QLatin1String("en");
    const QString norm = en ? QStringLiteral("en") : QStringLiteral("fr");
    if (norm == m_lang)
        return;
    m_lang = norm;
    m_loc = en ? QLocale(QLocale::English, QLocale::UnitedStates) : QLocale(QLocale::French, QLocale::France);
    m_loc.setNumberOptions(QLocale::DefaultNumberOptions);
    emit languageChanged();
}

Fmt *Fmt::create(QQmlEngine *, QJSEngine *)
{
    QQmlEngine::setObjectOwnership(g_fmt, QQmlEngine::CppOwnership);
    return g_fmt;
}

void Fmt::setTimeZone(const QString &iana)
{
    if (iana.isEmpty())
        return;
    QTimeZone tz(iana.toUtf8());
    if (tz.isValid())
        m_tz = tz;
}

bool Fmt::valid(const QVariant &v) const
{
    if (!v.isValid() || v.isNull())
        return false;
    bool ok = false;
    const double d = v.toDouble(&ok);
    return ok && std::isfinite(d);
}

QDateTime Fmt::local(const QVariant &ts) const
{
    return QDateTime::fromSecsSinceEpoch(static_cast<qint64>(ts.toDouble()), m_tz);
}

QString Fmt::num(const QVariant &v, int decimals) const
{
    if (!valid(v))
        return DASH;
    double d = v.toDouble();
    if (std::fabs(d) < 0.5 * std::pow(10.0, -decimals))
        d = 0.0;  // avoid "-0"
    QString s = m_loc.toString(d, 'f', decimals);
    s.replace(QLatin1Char('-'), QStringLiteral("−"));
    return s;
}

QString Fmt::pct(const QVariant &v, int decimals) const
{
    if (!valid(v))
        return DASH;
    return num(v, decimals) + (m_lang == QLatin1String("en") ? QString() : NNB) + QLatin1Char('%');
}

QString Fmt::signedNum(const QVariant &v, int decimals) const
{
    if (!valid(v))
        return DASH;
    const double d = v.toDouble();
    const QString body = num(std::fabs(d), decimals);
    if (body == num(0.0, decimals))
        return body;
    return (d > 0 ? QStringLiteral("+") : QStringLiteral("−")) + body;
}

QString Fmt::pts(const QVariant &v) const
{
    if (!valid(v))
        return DASH;
    const double d = v.toDouble();
    return num(d, std::fabs(d) < 10 ? 1 : 0) + NB + QStringLiteral("pts");
}

QString Fmt::rate(const QVariant &v) const
{
    if (!valid(v))
        return DASH;
    const double d = v.toDouble();
    return num(d, std::fabs(d) < 10 ? 1 : 0) + NB + QStringLiteral("pts/h");
}

QString Fmt::usd(const QVariant &v) const
{
    if (!valid(v))
        return DASH;
    const double d = v.toDouble();
    const QString n = num(d, std::fabs(d) < 100 ? (std::fabs(d) < 10 ? 2 : 1) : 0);
    return m_lang == QLatin1String("en") ? QLatin1Char('$') + n : n + NB + QLatin1Char('$');
}

QString Fmt::eur(const QVariant &v, int decimals) const
{
    if (!valid(v))
        return DASH;
    const QString n = num(v, decimals);
    return m_lang == QLatin1String("en") ? QStringLiteral("€") + n : n + NB + QStringLiteral("€");
}

QString Fmt::compact(const QVariant &v) const
{
    if (!valid(v))
        return DASH;
    const double d = v.toDouble();
    const double a = std::fabs(d);
    if (a >= 1e9)
        return num(d / 1e9, a >= 1e10 ? 0 : 1) + NB + QStringLiteral("G");
    if (a >= 1e6)
        return num(d / 1e6, a >= 1e7 ? 0 : 1) + NB + QStringLiteral("M");
    if (a >= 1e4)
        return num(d / 1e3, 0) + NB + QStringLiteral("k");
    return num(d, 0);
}

QString Fmt::bytes(const QVariant &v) const
{
    if (!valid(v))
        return DASH;
    const double d = v.toDouble();
    if (d >= 1e9)
        return num(d / 1e9, 1) + NB + tr("Go");
    if (d >= 1e6)
        return num(d / 1e6, 1) + NB + tr("Mo");
    if (d >= 1e3)
        return num(d / 1e3, 0) + NB + tr("ko");
    return num(d, 0) + NB + tr("o");
}

QString Fmt::factor(const QVariant &v) const
{
    if (!valid(v))
        return DASH;
    return QStringLiteral("×") + num(v, 1);
}

QString Fmt::duration(const QVariant &seconds) const
{
    if (!valid(seconds))
        return DASH;
    qint64 s = static_cast<qint64>(std::llround(std::fabs(seconds.toDouble())));
    const qint64 d = s / 86400;
    const qint64 h = (s % 86400) / 3600;
    const qint64 m = (s % 3600) / 60;
    if (d > 0)
        return h > 0 ? tr("%1 j %2 h").arg(d).arg(h) : tr("%1 j").arg(d);
    if (h > 0)
        return m > 0 ? tr("%1 h %2").arg(h).arg(m, 2, 10, QLatin1Char('0')) : tr("%1 h").arg(h);
    return tr("%1 min").arg(std::max<qint64>(1, m));
}

QString Fmt::hours(const QVariant &h) const
{
    if (!valid(h))
        return DASH;
    const double d = h.toDouble();
    return num(d, d < 10 ? 1 : 0) + NB + QLatin1Char('h');
}

QString Fmt::relative(const QVariant &ts, const QVariant &now) const
{
    if (!valid(ts) || !valid(now))
        return DASH;
    const double delta = ts.toDouble() - now.toDouble();
    if (std::fabs(delta) < 60)
        return tr("à l'instant");
    return delta > 0 ? tr("dans %1").arg(duration(delta)) : tr("il y a %1").arg(duration(-delta));
}

QString Fmt::time(const QVariant &ts) const
{
    if (!valid(ts))
        return DASH;
    const QTime t = local(ts).time();
    if (t.minute() == 0)
        return tr("%1 h", "clock time, on the hour").arg(t.hour());
    return tr("%1 h %2", "clock time with minutes").arg(t.hour()).arg(t.minute(), 2, 10, QLatin1Char('0'));
}

QString Fmt::weekday(const QVariant &ts) const
{
    if (!valid(ts))
        return DASH;
    return m_loc.dayName(local(ts).date().dayOfWeek(), QLocale::ShortFormat);
}

QString Fmt::dayNum(const QVariant &ts) const
{
    if (!valid(ts))
        return DASH;
    return QString::number(local(ts).date().day());
}

QString Fmt::day(const QVariant &ts) const
{
    if (!valid(ts))
        return DASH;
    const QDate d = local(ts).date();
    return QStringLiteral("%1 %2 %3")
        .arg(m_loc.dayName(d.dayOfWeek(), QLocale::ShortFormat))
        .arg(d.day())
        .arg(m_loc.standaloneMonthName(d.month(), QLocale::ShortFormat));
}

QString Fmt::dayLong(const QVariant &ts) const
{
    if (!valid(ts))
        return DASH;
    const QDate d = local(ts).date();
    return QStringLiteral("%1 %2 %3")
        .arg(m_loc.dayName(d.dayOfWeek(), QLocale::LongFormat))
        .arg(d.day())
        .arg(m_loc.monthName(d.month(), QLocale::LongFormat));
}

QString Fmt::dateTime(const QVariant &ts) const
{
    if (!valid(ts))
        return DASH;
    return tr("%1 à %2").arg(day(ts), time(ts));
}

QString Fmt::date(const QVariant &ts) const
{
    if (!valid(ts))
        return DASH;
    return local(ts).date().toString(tr("dd/MM/yyyy"));
}

QString Fmt::isoDate(const QVariant &ts) const
{
    if (!valid(ts))
        return DASH;
    return local(ts).date().toString(Qt::ISODate);
}

QString Fmt::range(const QVariant &from, const QVariant &to) const
{
    if (!valid(from) || !valid(to))
        return DASH;
    const QDate a = local(from).date();
    // A window ending at 21 h on the 19th is "12 – 19 nov."; an exclusive midnight end is the day before.
    QDateTime endDt = local(to);
    if (endDt.time() == QTime(0, 0))
        endDt = endDt.addSecs(-1);
    const QDate b = endDt.date();
    const QString mb = m_loc.standaloneMonthName(b.month(), QLocale::ShortFormat);
    const QString dash = QStringLiteral(" – ");
    if (a.month() == b.month() && a.year() == b.year())
        return QStringLiteral("%1%2%3%4%5").arg(a.day()).arg(dash).arg(b.day()).arg(NB, mb);
    return QStringLiteral("%1%2%3%4%5%6%7")
        .arg(a.day())
        .arg(NB, m_loc.standaloneMonthName(a.month(), QLocale::ShortFormat), dash)
        .arg(b.day())
        .arg(NB, mb);
}

QString Fmt::weekdayName(int index) const
{
    return m_loc.dayName(std::clamp(index, 0, 6) + 1, QLocale::LongFormat);
}

QString Fmt::weekdayShort(int index) const
{
    return m_loc.dayName(std::clamp(index, 0, 6) + 1, QLocale::ShortFormat);
}

int Fmt::localHour(const QVariant &ts) const
{
    return valid(ts) ? local(ts).time().hour() : 0;
}

QVariantList Fmt::dayStarts(const QVariant &from, const QVariant &to) const
{
    QVariantList out;
    if (!valid(from) || !valid(to))
        return out;
    const qint64 end = static_cast<qint64>(to.toDouble());
    QDate d = local(from).date().addDays(1);
    for (int guard = 0; guard < 400; ++guard, d = d.addDays(1)) {
        const qint64 t = QDateTime(d, QTime(0, 0), m_tz).toSecsSinceEpoch();
        if (t >= end)
            break;
        out << static_cast<double>(t);
    }
    return out;
}

double Fmt::parseDate(const QString &text) const
{
    const QString t = text.trimmed();
    QDate d = QDate::fromString(t, QStringLiteral("d/M/yyyy"));
    if (!d.isValid())
        d = QDate::fromString(t, Qt::ISODate);
    if (!d.isValid())
        return 0;
    return static_cast<double>(QDateTime(d, QTime(0, 0), m_tz).toSecsSinceEpoch());
}

QString Fmt::family(const QString &f) const
{
    const QHash<QString, QString> names{
        {QStringLiteral("fable"), QStringLiteral("Fable")},
        {QStringLiteral("opus"), QStringLiteral("Opus")},
        {QStringLiteral("sonnet"), QStringLiteral("Sonnet")},
        {QStringLiteral("haiku"), QStringLiteral("Haiku")},
        {QStringLiteral("other"), tr("Autre")},
        {QStringLiteral("non_local"), tr("Hors de cette machine")},
    };
    const auto it = names.constFind(f);
    if (it != names.cend())
        return *it;
    return f.isEmpty() ? DASH : f.left(1).toUpper() + f.mid(1);
}

QString Fmt::effort(const QString &e) const
{
    const QHash<QString, QString> names{
        {QStringLiteral("low"), tr("faible")},
        {QStringLiteral("medium"), tr("moyen")},
        {QStringLiteral("high"), tr("élevé")},
        {QStringLiteral("xhigh"), tr("très élevé")},
        {QStringLiteral("max"), tr("max")},
        {QStringLiteral("unknown"), tr("inconnu")},
    };
    return names.value(e, e);
}

QString Fmt::mode(const QString &m) const
{
    const qsizetype colon = m.indexOf(QLatin1Char(':'));
    if (colon < 0)
        return family(m);
    return family(m.left(colon)) + tr(" · effort ") + effort(m.mid(colon + 1));
}

QString Fmt::entrypoint(const QString &e) const
{
    const QHash<QString, QString> names{
        {QStringLiteral("claude-desktop"), QStringLiteral("Claude Desktop")},
        {QStringLiteral("cli"), tr("Terminal")},
        {QStringLiteral("claude-vscode"), QStringLiteral("VS Code")},
        {QStringLiteral("sdk-ts"), QStringLiteral("SDK")},
        {QStringLiteral("sdk-py"), QStringLiteral("SDK")},
    };
    return names.value(e, e.isEmpty() ? DASH : e);
}

QString Fmt::regime(const QString &r) const
{
    const QHash<QString, QString> names{
        {QStringLiteral("busy"), tr("Semaine de cours")},
        {QStringLiteral("free"), tr("Vacances")},
        {QStringLiteral("normal"), tr("Semaine normale")},
        {QStringLiteral("away"), tr("Absence")},
    };
    return names.value(r, r);
}
