// Linux only: reads the desktop portal's colour scheme and listens to its changes.
#include "appearance.h"

#include <QDBusConnection>
#include <QDBusMessage>
#include <QDBusPendingCallWatcher>
#include <QDBusVariant>

namespace {

const QString kService = QStringLiteral("org.freedesktop.portal.Desktop");
const QString kPath = QStringLiteral("/org/freedesktop/portal/desktop");
const QString kIface = QStringLiteral("org.freedesktop.portal.Settings");
const QString kNamespace = QStringLiteral("org.freedesktop.appearance");
const QString kKey = QStringLiteral("color-scheme");

/// The value comes wrapped in one variant (ReadOne, SettingChanged) or two (the older Read).
int schemeFrom(QVariant v)
{
    while (v.userType() == qMetaTypeId<QDBusVariant>())
        v = v.value<QDBusVariant>().variant();
    bool ok = false;
    const uint u = v.toUInt(&ok);
    return ok && u <= 2 ? static_cast<int>(u) : 0;
}

} // namespace

class PortalWatch : public QObject
{
    Q_OBJECT

public:
    explicit PortalWatch(SystemAppearance *target) : QObject(target), m_target(target)
    {
        QDBusConnection bus = QDBusConnection::sessionBus();
        if (!bus.isConnected())
            return;
        bus.connect(kService, kPath, kIface, QStringLiteral("SettingChanged"), this,
                    SLOT(changed(QString,QString,QDBusVariant)));
        // The first answer is awaited (a few ms) so that the first frame has the right colours;
        // a portal that is still starting answers later, asynchronously.
        QDBusMessage reply = bus.call(request(QStringLiteral("ReadOne")), QDBus::Block, 400);
        if (reply.errorName() == QLatin1String("org.freedesktop.DBus.Error.UnknownMethod"))
            reply = bus.call(request(QStringLiteral("Read")), QDBus::Block, 400);
        if (reply.type() == QDBusMessage::ReplyMessage && !reply.arguments().isEmpty()) {
            m_target->setPortalScheme(schemeFrom(reply.arguments().constFirst()));
        } else if (reply.errorName() == QLatin1String("org.freedesktop.DBus.Error.NoReply")) {
            auto *w = new QDBusPendingCallWatcher(bus.asyncCall(request(QStringLiteral("ReadOne")), 20000), this);
            connect(w, &QDBusPendingCallWatcher::finished, this, [this, w] {
                w->deleteLater();
                const QDBusMessage r = w->reply();
                if (r.type() == QDBusMessage::ReplyMessage && !r.arguments().isEmpty())
                    m_target->setPortalScheme(schemeFrom(r.arguments().constFirst()));
            });
        }
    }

public slots:
    void changed(const QString &ns, const QString &key, const QDBusVariant &value)
    {
        if (ns == kNamespace && key == kKey)
            m_target->setPortalScheme(schemeFrom(value.variant()));
    }

private:
    static QDBusMessage request(const QString &method)
    {
        QDBusMessage m = QDBusMessage::createMethodCall(kService, kPath, kIface, method);
        m << kNamespace << kKey;
        return m;
    }

    SystemAppearance *m_target;
};

void startPortalWatch(SystemAppearance *target) { new PortalWatch(target); }

#include "portal_linux.moc"
