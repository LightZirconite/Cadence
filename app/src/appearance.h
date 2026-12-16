// SystemAppearance: whether the desktop asks for dark colours, kept current while the app runs.
#pragma once

#include <QObject>

/// Linux: the desktop portal's `org.freedesktop.appearance color-scheme` decides (KDE, GNOME and
/// the others publish it and signal every change, e.g. an automatic day/night switch). Without a
/// portal answer, the application palette decides: Qt's own colour-scheme guess is wrong on some
/// desktops (KDE without its platform plugin, as in the bundled Qt, says Light under a dark
/// palette). macOS: Qt's colour scheme, which follows the system.
class SystemAppearance : public QObject
{
    Q_OBJECT

public:
    explicit SystemAppearance(QObject *parent = nullptr);
    bool dark() const { return m_dark; }
    /// The portal's colour scheme: 0 no preference, 1 dark, 2 light (from the Linux listener).
    void setPortalScheme(int scheme);

signals:
    void darkChanged();

protected:
    bool eventFilter(QObject *watched, QEvent *event) override;

private:
    void update();
    int m_portal = 0;
    bool m_dark = true;
};
