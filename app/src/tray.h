// Tray icon: a ring showing the primary meter, coloured by the advice tone.
#pragma once

#include <QObject>
#include <QPixmap>
#include <QVariantMap>

class QWindow;
class QMenu;
class QAction;
class Backend;
#ifdef HAVE_KSNI
class KStatusNotifierItem;
#else
class QSystemTrayIcon;
#endif

class Tray : public QObject
{
    Q_OBJECT
public:
    Tray(QWindow *window, Backend *backend, QObject *parent = nullptr);
    ~Tray() override;

    bool available() const;
    /// Ring icon (also used for the window icon); `pct` < 0 draws an empty ring.
    static QPixmap ring(int size, double pct, const QString &tone);
    static QString tooltipText(const QVariantMap &dashboard, double now);

    void showWindow(const QString &activationToken = {});
    void toggleWindow();

private:
    void update(const QVariantMap &dashboard);

    QWindow *m_window;
    Backend *m_backend;
    QMenu *m_menu = nullptr;
    QAction *m_actOpen = nullptr;
    QAction *m_actRefresh = nullptr;
    QAction *m_actQuit = nullptr;
#ifdef HAVE_KSNI
    KStatusNotifierItem *m_sni = nullptr;
#else
    QSystemTrayIcon *m_icon = nullptr;
#endif
    QString m_lastKey;
};
