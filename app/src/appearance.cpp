#include "appearance.h"

#include <QEvent>
#include <QGuiApplication>
#include <QPalette>
#include <QStyleHints>

#ifdef Q_OS_LINUX
void startPortalWatch(SystemAppearance *target);  // portal_linux.cpp
#endif

SystemAppearance::SystemAppearance(QObject *parent) : QObject(parent)
{
    qApp->installEventFilter(this);
    connect(QGuiApplication::styleHints(), &QStyleHints::colorSchemeChanged, this, &SystemAppearance::update);
    update();
#ifdef Q_OS_LINUX
    startPortalWatch(this);
#endif
}

void SystemAppearance::setPortalScheme(int scheme)
{
    m_portal = scheme;
    update();
}

bool SystemAppearance::eventFilter(QObject *watched, QEvent *event)
{
    if (watched == qApp && event->type() == QEvent::ApplicationPaletteChange)
        update();
    return QObject::eventFilter(watched, event);
}

void SystemAppearance::update()
{
    const bool paletteDark = QGuiApplication::palette().color(QPalette::Window).lightnessF() < 0.5;
    bool dark = paletteDark;
    if (m_portal == 1 || m_portal == 2) {
        dark = m_portal == 1;
    } else {
#ifndef Q_OS_LINUX
        const Qt::ColorScheme s = QGuiApplication::styleHints()->colorScheme();
        if (s != Qt::ColorScheme::Unknown)
            dark = s == Qt::ColorScheme::Dark;
#endif
    }
    if (dark == m_dark)
        return;
    m_dark = dark;
    emit darkChanged();
}
