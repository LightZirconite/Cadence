#include "tray.h"

#include "backend.h"
#include "fmt.h"

#include <QApplication>
#include <QDateTime>
#include <QIcon>
#include <QMenu>
#include <QPainter>
#include <QPainterPath>
#include <QWindow>
#include <cmath>

#ifdef HAVE_KSNI
#include <KStatusNotifierItem>
#else
#include <QSystemTrayIcon>
#endif
#ifdef HAVE_KWINDOWSYSTEM
#include <KWindowSystem>
#endif

namespace {
QColor toneColor(const QString &tone)
{
    if (tone == QLatin1String("ok"))
        return QColor(0x34, 0xC3, 0x8F);
    if (tone == QLatin1String("warn"))
        return QColor(0xF0, 0xA4, 0x3A);
    if (tone == QLatin1String("danger"))
        return QColor(0xF2, 0x60, 0x6A);
    if (tone == QLatin1String("opportunity"))
        return QColor(0xA4, 0x94, 0xFA);
    return QColor(0x6E, 0x93, 0xFF);  // info
}

QVariantMap primaryMeter(const QVariantMap &d)
{
    const QVariantList meters = d.value(QStringLiteral("engine")).toMap().value(QStringLiteral("meters")).toList();
    for (const QVariant &m : meters)
        if (m.toMap().value(QStringLiteral("key")).toString() == QLatin1String("weekly_all"))
            return m.toMap();
    return meters.isEmpty() ? QVariantMap{} : meters.first().toMap();
}
} // namespace

Tray::Tray(QWindow *window, Backend *backend, QObject *parent)
    : QObject(parent), m_window(window), m_backend(backend)
{
    m_menu = new QMenu();
    m_actOpen = m_menu->addAction(QIcon::fromTheme(QStringLiteral("window")), tr("Ouvrir"), this,
                                  [this] { showWindow(); });
    m_actRefresh = m_menu->addAction(QIcon::fromTheme(QStringLiteral("view-refresh")), tr("Rafraîchir"), backend,
                                     &Backend::refresh);
    m_menu->addSeparator();
    m_actQuit = m_menu->addAction(QIcon::fromTheme(QStringLiteral("application-exit")), tr("Quitter"), qApp,
                                  &QCoreApplication::quit);

#ifdef HAVE_KSNI
    m_sni = new KStatusNotifierItem(QStringLiteral("cld-help"), this);
    m_sni->setTitle(QStringLiteral("Cadence"));
    m_sni->setCategory(KStatusNotifierItem::ApplicationStatus);
    m_sni->setStatus(KStatusNotifierItem::Active);
    m_sni->setStandardActionsEnabled(false);
    m_sni->setContextMenu(m_menu);
    m_sni->setIconByPixmap(QIcon(ring(64, -1, QStringLiteral("info"))));
    m_sni->setToolTip(QIcon(), QStringLiteral("Cadence"), tr("Suivi du quota Claude"));
    connect(m_sni, &KStatusNotifierItem::activateRequested, this, [this](bool, const QPoint &) {
        toggleWindow();
    });
#else
    m_icon = new QSystemTrayIcon(QIcon(ring(64, -1, QStringLiteral("info"))), this);
    m_icon->setContextMenu(m_menu);
    m_icon->setToolTip(QStringLiteral("Cadence"));
    connect(m_icon, &QSystemTrayIcon::activated, this, [this](QSystemTrayIcon::ActivationReason r) {
        if (r == QSystemTrayIcon::Trigger)
            toggleWindow();
    });
    if (QSystemTrayIcon::isSystemTrayAvailable())
        m_icon->show();
#endif
    connect(backend, &Backend::languageChanged, this, [this] {
        m_actOpen->setText(tr("Ouvrir"));
        m_actRefresh->setText(tr("Rafraîchir"));
        m_actQuit->setText(tr("Quitter"));
        m_lastKey.clear();
#ifdef HAVE_KSNI
        m_sni->setToolTip(QIcon(), QStringLiteral("Cadence"), tr("Suivi du quota Claude"));
#endif
        if (m_backend->hasData())
            update(m_backend->dashboard());
    });
    connect(backend, &Backend::snapshot, this, &Tray::update);
    if (backend->hasData())
        update(backend->dashboard());
}

Tray::~Tray() { delete m_menu; }

bool Tray::available() const
{
#ifdef HAVE_KSNI
    return true;  // the watcher may appear later; KSNI falls back to a legacy icon itself
#else
    return QSystemTrayIcon::isSystemTrayAvailable();
#endif
}

void Tray::showWindow(const QString &activationToken)
{
#ifdef HAVE_KWINDOWSYSTEM
    QString token = activationToken;
#ifdef HAVE_KSNI
    if (token.isEmpty() && m_sni)
        token = m_sni->providedToken();
#endif
    if (!token.isEmpty())
        KWindowSystem::setCurrentXdgActivationToken(token);
#else
    Q_UNUSED(activationToken);
#endif
    if (m_window->visibility() == QWindow::Minimized)
        m_window->showNormal();
    else
        m_window->show();
    m_window->raise();
#ifdef HAVE_KWINDOWSYSTEM
    KWindowSystem::activateWindow(m_window);
#else
    m_window->requestActivate();
#endif
}

void Tray::toggleWindow()
{
    if (m_window->isVisible() && m_window->isActive())
        m_window->hide();
    else
        showWindow();
}

QPixmap Tray::ring(int size, double pct, const QString &tone)
{
    QPixmap pm(size, size);
    pm.fill(Qt::transparent);
    QPainter p(&pm);
    p.setRenderHint(QPainter::Antialiasing);
    const double w = size * 0.16;
    const QRectF r(w / 2 + size * 0.04, w / 2 + size * 0.04, size - w - size * 0.08, size - w - size * 0.08);
    QPen track(QColor(140, 146, 158, 150), w, Qt::SolidLine, Qt::RoundCap);
    p.setPen(track);
    // 270-degree arc open at the bottom, as the in-app gauges (Qt: 16th of degrees, counter-clockwise).
    p.drawArc(r, 225 * 16, -270 * 16);
    if (pct > 0) {
        QPen used(toneColor(tone), w, Qt::SolidLine, Qt::RoundCap);
        p.setPen(used);
        const double sweep = std::clamp(pct, 0.0, 100.0) / 100.0 * 270.0;
        p.drawArc(r, 225 * 16, -static_cast<int>(std::lround(sweep * 16)));
    }
    if (pct >= 0) {
        // centre dot in the tone colour: readable even at 16 px
        p.setPen(Qt::NoPen);
        p.setBrush(toneColor(tone));
        const double d = size * 0.2;
        p.drawEllipse(QRectF(size / 2.0 - d / 2, size / 2.0 - d / 2, d, d));
    }
    return pm;
}

QString Tray::tooltipText(const QVariantMap &d, double now)
{
    const QVariantMap m = primaryMeter(d);
    if (m.isEmpty())
        return tr("En attente des données");
    Fmt *f = Fmt::instance();
    const QVariantMap fc = m.value(QStringLiteral("forecast")).toMap();
    QString s = f->pct(m.value(QStringLiteral("used_pct_est")));
    if (fc.value(QStringLiteral("method")).toString() != QLatin1String("none"))
    {
        const double p50 = fc.value(QStringLiteral("p50")).toDouble();
        s += QStringLiteral(" → ") + (p50 > 200 ? tr("plus de 200 %") : f->pct(fc.value(QStringLiteral("p50"))));
    }
    s += tr(" · reset %1").arg(f->relative(m.value(QStringLiteral("window_end")), now));
    return s;
}

void Tray::update(const QVariantMap &d)
{
    const QVariantMap m = primaryMeter(d);
    const QString tone = d.value(QStringLiteral("engine")).toMap().value(QStringLiteral("advice")).toMap()
                             .value(QStringLiteral("tone")).toString();
    const double pct = m.isEmpty() ? -1 : m.value(QStringLiteral("used_pct_est")).toDouble();
    const double now = m_backend->fixtureMode() ? m_backend->now()
                                                : static_cast<double>(QDateTime::currentSecsSinceEpoch());
    const QString tip = tooltipText(d, now);
    const QString key = QStringLiteral("%1|%2|%3").arg(std::lround(pct * 10)).arg(tone, tip);
    if (key == m_lastKey)
        return;
    m_lastKey = key;
    const QIcon icon(ring(64, pct, tone.isEmpty() ? QStringLiteral("info") : tone));
    m_window->setIcon(icon);
#ifdef HAVE_KSNI
    m_sni->setIconByPixmap(icon);
    m_sni->setToolTip(QIcon(), QStringLiteral("Cadence"), tip);
#else
    m_icon->setIcon(icon);
    m_icon->setToolTip(QStringLiteral("Cadence\n") + tip);
#endif
}
