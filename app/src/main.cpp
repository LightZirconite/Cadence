// Cadence (cld-help): Qt Quick front-end of the `cld` quota tracker.
//
//   cld-help [--tray] [--fixture DIR]
//   cld-help --fixture DIR --screenshot out.png --page overview [--size 1280x800] [--theme dark|light]
//            [--tab plan] [--scroll PX|end] [--click X,Y]... [--hover X,Y]

#include "backend.h"
#include "fmt.h"
#include "tray.h"

#include <QApplication>
#include <QCommandLineParser>
#include <QCryptographicHash>
#include <QDir>
#include <QElapsedTimer>
#include <QFile>
#include <QFileInfo>
#include <QFont>
#include <QIcon>
#include <QLocalServer>
#include <QPainter>
#include <QLocalSocket>
#include <QMouseEvent>
#include <QQmlApplicationEngine>
#include <QQuickStyle>
#include <QQuickWindow>
#include <QSGRendererInterface>
#include <QStandardPaths>
#include <QTranslator>
#include <QLocale>
#include <QTimer>
#include <QQuickItem>
#include <algorithm>
#include <cmath>
#include <unistd.h>
#include <cstdio>
#ifdef Q_OS_MACOS
#include <QDateTime>
#include <sys/sysctl.h>
#include <sys/types.h>
#endif

namespace {

struct Endpoint
{
    QString name;
    bool abstract = false;
};

/// Single-instance socket. A file in the runtime (or, during development, the state) directory;
/// when that path is too long for a Unix socket (108 bytes, 104 on macOS), a name derived from
/// the directory instead: in the Linux abstract namespace, so nothing is written anywhere, or on
/// macOS a socket file in the per-user temporary directory.
Endpoint socketEndpoint()
{
    QString dir = qEnvironmentVariable("CLD_HELP_STATE_DIR");
    if (dir.isEmpty())
        dir = QStandardPaths::writableLocation(QStandardPaths::RuntimeLocation);
    if (dir.isEmpty())
        dir = QDir::tempPath();
    const QString path = dir + QStringLiteral("/cld-help.sock");
    if (path.toLocal8Bit().size() < 100)
        return {path, false};
    const QByteArray h = QCryptographicHash::hash(dir.toUtf8(), QCryptographicHash::Sha1).toHex().left(12);
    const QString name = QStringLiteral("cld-help-%1-%2").arg(getuid()).arg(QString::fromLatin1(h));
#ifdef Q_OS_LINUX
    return {name, true};
#else
    return {QDir::tempPath() + QLatin1Char('/') + name + QStringLiteral(".sock"), false};
#endif
}

/// Returns true when another instance answered (it has been asked to show its window).
bool forwardToRunningInstance(const Endpoint &ep)
{
    QLocalSocket sock;
    if (ep.abstract)
        sock.setSocketOptions(QLocalSocket::AbstractNamespaceOption);
    sock.connectToServer(ep.name);
    if (!sock.waitForConnected(300))
        return false;
    const QByteArray token = qgetenv("XDG_ACTIVATION_TOKEN");
    sock.write(QByteArray("show\t") + token + '\n');
    sock.waitForBytesWritten(500);
    sock.disconnectFromServer();
    return true;
}

/// Milliseconds since this process was created (Linux /proc, 10 ms resolution; macOS sysctl),
/// -1 if unknown.
long long processAgeMs()
{
#ifdef Q_OS_MACOS
    int mib[4] = {CTL_KERN, KERN_PROC, KERN_PROC_PID, static_cast<int>(getpid())};
    struct kinfo_proc kp {};
    size_t len = sizeof(kp);
    if (sysctl(mib, 4, &kp, &len, nullptr, 0) != 0 || len == 0)
        return -1;
    const struct timeval start = kp.kp_proc.p_starttime;
    return QDateTime::currentMSecsSinceEpoch()
           - (static_cast<long long>(start.tv_sec) * 1000 + start.tv_usec / 1000);
#else
    QFile stat(QStringLiteral("/proc/self/stat"));
    QFile up(QStringLiteral("/proc/uptime"));
    if (!stat.open(QIODevice::ReadOnly) || !up.open(QIODevice::ReadOnly))
        return -1;
    const QByteArray st = stat.readAll();
    const int close = st.lastIndexOf(')');  // the command name may contain spaces
    const QList<QByteArray> f = st.mid(close + 2).split(' ');
    if (f.size() < 20)
        return -1;
    const double startS = f.at(19).toDouble() / static_cast<double>(sysconf(_SC_CLK_TCK));
    const double uptimeS = up.readAll().split(' ').value(0).toDouble();
    return std::llround((uptimeS - startS) * 1000.0);
#endif
}

/// UI language at start: CADENCE_LANG ("fr"/"en") first, then the system UI language (French if it
/// is French, English otherwise). The dashboard's "lang" field takes over once a snapshot arrives.
QString startLanguage(bool *pinned)
{
    const QString env = qEnvironmentVariable("CADENCE_LANG").trimmed().toLower().left(2);
    if (env == QLatin1String("fr") || env == QLatin1String("en")) {
        *pinned = true;
        return env;
    }
    *pinned = false;
    const QStringList ui = QLocale::system().uiLanguages();
    const QString first = ui.isEmpty() ? QLocale::system().name() : ui.constFirst();
    return first.startsWith(QLatin1String("fr"), Qt::CaseInsensitive) ? QStringLiteral("fr") : QStringLiteral("en");
}

} // namespace

int main(int argc, char *argv[])
{
    QApplication::setApplicationName(QStringLiteral("cld-help"));
    QApplication::setApplicationDisplayName(QStringLiteral("Cadence"));
    QApplication::setApplicationVersion(QStringLiteral(CLD_HELP_VERSION));
    QApplication::setDesktopFileName(QStringLiteral("cld-help"));
    QApplication app(argc, argv);
    QElapsedTimer startClock;
    startClock.start();

    // French is the source language of every string; English is a translator installed on top.
    bool languagePinned = false;
    const QString startLang = startLanguage(&languagePinned);
    QTranslator enTranslator;
    bool enInstalled = false;
    const bool enLoaded = enTranslator.load(QStringLiteral(":/i18n/cadence_en.qm"));
    QQmlApplicationEngine *enginePtr = nullptr;
    Fmt fmt(nullptr);
    auto applyLanguage = [&](const QString &lang) {
        const bool en = lang == QLatin1String("en");
        if (en && !enInstalled && enLoaded)
            enInstalled = QCoreApplication::installTranslator(&enTranslator);
        else if (!en && enInstalled) {
            QCoreApplication::removeTranslator(&enTranslator);
            enInstalled = false;
        }
        fmt.setLanguage(lang);
        if (enginePtr)
            enginePtr->retranslate();
    };
    applyLanguage(startLang);

    QCommandLineParser parser;
    parser.setApplicationDescription(QCoreApplication::translate("main", "Cadence — suivi du quota Claude"));
    parser.addHelpOption();
    parser.addVersionOption();
    QCommandLineOption fixtureOpt(QStringLiteral("fixture"), QStringLiteral("Read data from a fixture directory."),
                                  QStringLiteral("DIR"));
    QCommandLineOption shotOpt(QStringLiteral("screenshot"), QStringLiteral("Render one page to a PNG and exit."),
                               QStringLiteral("FILE"));
    QCommandLineOption pageOpt(QStringLiteral("page"),
                               QStringLiteral("Initial page: overview, week, history, stats, plan, settings."),
                               QStringLiteral("ID"), QStringLiteral("overview"));
    QCommandLineOption sizeOpt(QStringLiteral("size"), QStringLiteral("Window size, e.g. 1280x800."),
                               QStringLiteral("WxH"));
    QCommandLineOption themeOpt(QStringLiteral("theme"), QStringLiteral("Force the theme: dark or light."),
                                QStringLiteral("THEME"));
    QCommandLineOption trayOpt(QStringLiteral("tray"), QStringLiteral("Start hidden in the system tray."));
    QCommandLineOption scrollOpt(QStringLiteral("scroll"),
                                 QStringLiteral("Screenshot mode: scroll the page down by PX pixels (or 'end')."),
                                 QStringLiteral("PX"));
    QCommandLineOption tabOpt(QStringLiteral("tab"),
                              QStringLiteral("Initial tab of the page (overview: today, plan)."),
                              QStringLiteral("ID"));
    QCommandLineOption clickOpt(QStringLiteral("click"),
                                QStringLiteral("Screenshot mode: click at X,Y (window pixels) after the scroll; "
                                               "may be repeated, each click waits for the page to settle."),
                                QStringLiteral("X,Y"));
    QCommandLineOption hoverOpt(QStringLiteral("hover"),
                                QStringLiteral("Screenshot mode: leave the pointer at X,Y after the clicks (shows a tooltip)."),
                                QStringLiteral("X,Y"));
    QCommandLineOption timingOpt(QStringLiteral("print-timing"),
                                 QStringLiteral("Print the time to the first frame on stderr."));
    QCommandLineOption hiddenOpt(QStringLiteral("hidden"),
                                 QStringLiteral("Start without showing the window, even without a tray (a second launch shows it)."));
    QCommandLineOption trayIconOpt(QStringLiteral("tray-icon"),
                                   QStringLiteral("Save the tray icon (PNG, 16 to 64 px strip) and print its tooltip, then exit."),
                                   QStringLiteral("FILE"));
    parser.addOptions({fixtureOpt, shotOpt, pageOpt, tabOpt, sizeOpt, themeOpt, trayOpt, scrollOpt, clickOpt,
                       hoverOpt, timingOpt, trayIconOpt, hiddenOpt});
    parser.process(app);

    BackendOptions opts;
    if (parser.isSet(fixtureOpt)) {
        opts.fixtureDir = QFileInfo(parser.value(fixtureOpt)).absoluteFilePath();
        if (!QFileInfo(opts.fixtureDir).isDir()) {
            std::fprintf(stderr, "cld-help: fixture directory not found: %s\n", qPrintable(opts.fixtureDir));
            return 2;
        }
    }
    opts.language = startLang;
    opts.languagePinned = languagePinned;
    opts.initialPage = parser.value(pageOpt);
    static const QStringList pages{QStringLiteral("overview"), QStringLiteral("week"), QStringLiteral("history"),
                                   QStringLiteral("stats"), QStringLiteral("plan"), QStringLiteral("settings")};
    if (!pages.contains(opts.initialPage)) {
        std::fprintf(stderr, "cld-help: unknown page '%s'\n", qPrintable(opts.initialPage));
        return 2;
    }
    opts.initialTab = parser.value(tabOpt);
    opts.forcedTheme = parser.value(themeOpt);
    if (!opts.forcedTheme.isEmpty() && opts.forcedTheme != QLatin1String("dark")
        && opts.forcedTheme != QLatin1String("light")) {
        std::fprintf(stderr, "cld-help: --theme must be dark or light\n");
        return 2;
    }
    const QString shotPath = parser.value(shotOpt);
    opts.screenshot = !shotPath.isEmpty();
    opts.animations = !opts.screenshot;
    QSize size(1180, 760);
    if (parser.isSet(sizeOpt)) {
        const QStringList wh = parser.value(sizeOpt).split(QLatin1Char('x'));
        if (wh.size() == 2 && wh[0].toInt() >= 300 && wh[1].toInt() >= 300)
            size = QSize(wh[0].toInt(), wh[1].toInt());
    }

    // Single instance (not for screenshots): a second launch raises the first window.
    QLocalServer server;
    if (!opts.screenshot) {
        const Endpoint ep = socketEndpoint();
        if (forwardToRunningInstance(ep))
            return 0;
        if (ep.abstract) {
            server.setSocketOptions(QLocalServer::AbstractNamespaceOption);
        } else {
            QLocalServer::removeServer(ep.name);
            server.setSocketOptions(QLocalServer::UserAccessOption);
        }
        if (!server.listen(ep.name))
            std::fprintf(stderr, "cld-help: single-instance socket %s: %s\n", qPrintable(ep.name),
                         qPrintable(server.errorString()));
    }

    QFont font(QStringLiteral("Inter"));
    font.setPointSizeF(10);
    font.setFeature(QFont::Tag("tnum"), 1);  // tabular figures everywhere
    font.setFeature(QFont::Tag("cv11"), 1);  // single-storey a (Inter): calmer text
    QGuiApplication::setFont(font);
    QQuickStyle::setStyle(QStringLiteral("Basic"));
    // Software scene graph by default: the UI is mostly static, renders the same, and skips the
    // GPU driver stack (about 70 MB of RSS measured with Mesa: 193 MB -> 120 MB on the overview).
    // CLD_HELP_GPU=1, or Qt's own QT_QUICK_BACKEND / QSG_RHI_BACKEND, select the GPU again.
    if (qEnvironmentVariableIntValue("CLD_HELP_GPU") == 0 && qEnvironmentVariableIsEmpty("QT_QUICK_BACKEND")
        && qEnvironmentVariableIsEmpty("QSG_RHI_BACKEND"))
        QQuickWindow::setGraphicsApi(QSGRendererInterface::Software);

    Backend backend(opts);
    QObject::connect(&backend, &Backend::languageChanged, &app, applyLanguage);
    applyLanguage(backend.language());  // a fixture loaded by the constructor may carry another one
    fmt.setTimeZone(backend.dashboard().value(QStringLiteral("tz")).toString());
    QObject::connect(&backend, &Backend::snapshot, &fmt, [&fmt](const QVariantMap &d) {
        fmt.setTimeZone(d.value(QStringLiteral("tz")).toString());
    });

    if (parser.isSet(trayIconOpt)) {
        // Verification aid: the icon at the sizes Plasma uses, side by side, plus the tooltip text.
        const QVariantMap d = backend.dashboard();
        const QVariantList meters = d.value(QStringLiteral("engine")).toMap().value(QStringLiteral("meters")).toList();
        const double pct = meters.isEmpty() ? -1 : meters.first().toMap().value(QStringLiteral("used_pct_est")).toDouble();
        const QString tone = d.value(QStringLiteral("engine")).toMap().value(QStringLiteral("advice")).toMap()
                                 .value(QStringLiteral("tone")).toString();
        QImage strip(16 + 22 + 32 + 64 + 5 * 8, 64 + 16, QImage::Format_ARGB32_Premultiplied);
        strip.fill(QColor(opts.forcedTheme == QLatin1String("light") ? "#F2F3F5" : "#202124"));
        QPainter p(&strip);
        int x = 8;
        for (int sz : {16, 22, 32, 64}) {
            p.drawPixmap(x, 8 + (64 - sz) / 2, Tray::ring(sz, pct, tone.isEmpty() ? QStringLiteral("info") : tone));
            x += sz + 8;
        }
        p.end();
        const bool ok = strip.save(parser.value(trayIconOpt));
        std::fprintf(stdout, "%s\n", qPrintable(Tray::tooltipText(d, backend.now())));
        return ok ? 0 : 1;
    }

    QQmlApplicationEngine engine;
    enginePtr = &engine;
    engine.loadFromModule("Cadence", "Main");
    if (engine.rootObjects().isEmpty())
        return 1;
    auto *win = qobject_cast<QQuickWindow *>(engine.rootObjects().constFirst());
    if (!win)
        return 1;
    win->setIcon(QIcon(Tray::ring(64, -1, QStringLiteral("info"))));
    win->resize(size);

    if (parser.isSet(timingOpt)) {
        QObject::connect(win, &QQuickWindow::frameSwapped, &app, [&startClock] {
            static bool once = false;
            if (once)
                return;
            once = true;
            std::fprintf(stderr, "cld-help: first frame after %lld ms (%lld ms since the process started)\n",
                         static_cast<long long>(startClock.elapsed()), static_cast<long long>(processAgeMs()));
        }, Qt::DirectConnection);
    }

    if (opts.screenshot) {
        backend.setActive(true);
        win->show();
        // Wait until every API request issued by the page is answered, then let two frames settle.
        auto *poll = new QTimer(&app);
        auto *waited = new QElapsedTimer;
        waited->start();
        int quiet = 0;
        bool scrolled = !parser.isSet(scrollOpt);
        const QString scrollArg = parser.value(scrollOpt);
        QStringList clicks = parser.values(clickOpt);
        QString hover = parser.value(hoverOpt);
        QObject::connect(poll, &QTimer::timeout, &app, [&, poll, waited]() mutable {
            quiet = backend.pending() == 0 ? quiet + 1 : 0;
            if ((waited->elapsed() < 700 || quiet < 4) && waited->elapsed() < 10000)
                return;
            if (!scrolled) {
                // Scroll the current page's Flickable, then let a few frames settle.
                scrolled = true;
                quiet = 0;
                if (auto *flick = win->findChild<QQuickItem *>(QStringLiteral("pageFlick"))) {
                    const double maxY = std::max(0.0, flick->property("contentHeight").toDouble() - flick->height());
                    const double y = scrollArg == QLatin1String("end") ? maxY : std::min(maxY, scrollArg.toDouble());
                    flick->setProperty("contentY", y);
                }
                return;
            }
            if (!clicks.isEmpty()) {
                // A real press and release through the window, so that the handlers of the page
                // run exactly as for the user; then wait again until every request is answered.
                const QStringList xy = clicks.takeFirst().split(QLatin1Char(','));
                const QPointF pos(xy.value(0).toDouble(), xy.value(1).toDouble());
                const QPointF global = win->mapToGlobal(pos);
                QMouseEvent press(QEvent::MouseButtonPress, pos, global, Qt::LeftButton, Qt::LeftButton, Qt::NoModifier);
                QCoreApplication::sendEvent(win, &press);
                QMouseEvent release(QEvent::MouseButtonRelease, pos, global, Qt::LeftButton, Qt::NoButton, Qt::NoModifier);
                QCoreApplication::sendEvent(win, &release);
                quiet = 0;
                waited->restart();
                return;
            }
            if (!hover.isEmpty()) {
                const QStringList xy = hover.split(QLatin1Char(','));
                hover.clear();
                const QPointF pos(xy.value(0).toDouble(), xy.value(1).toDouble());
                QMouseEvent move(QEvent::MouseMove, pos, win->mapToGlobal(pos), Qt::NoButton, Qt::NoButton, Qt::NoModifier);
                QCoreApplication::sendEvent(win, &move);
                quiet = 0;
                waited->restart();
                return;
            }
            poll->stop();
            const QImage img = win->grabWindow();
            const bool ok = !img.isNull() && img.save(shotPath);
            std::fprintf(stderr, "cld-help: screenshot %s (%dx%d) %s\n", qPrintable(shotPath), img.width(),
                         img.height(), ok ? "saved" : "FAILED");
            delete waited;
            QCoreApplication::exit(ok ? 0 : 1);
        });
        poll->start(100);
        return app.exec();
    }

    Tray tray(win, &backend);
    backend.setTrayAvailable(tray.available());
    QApplication::setQuitOnLastWindowClosed(!tray.available());
#ifdef Q_OS_MACOS
    // The Dock icon, Spotlight or `open` only re-activate a running app (no second process, so the
    // single-instance socket is not used): show the window when the app is activated while it is
    // hidden in the menu bar. The first moments are ignored so that a `--tray` start stays hidden.
    app.setWindowIcon(QIcon(Tray::ring(128, -1, QStringLiteral("info"))));
    QObject::connect(&app, &QGuiApplication::applicationStateChanged, &tray,
                     [&tray, win, &startClock](Qt::ApplicationState s) {
                         if (s == Qt::ApplicationActive && !win->isVisible() && startClock.elapsed() > 1500)
                             tray.showWindow();
                     });
#endif

    QObject::connect(win, &QWindow::visibleChanged, &backend, [&backend](bool v) { backend.setActive(v); });
    QObject::connect(&server, &QLocalServer::newConnection, &app, [&server, &tray] {
        while (QLocalSocket *c = server.nextPendingConnection()) {
            QObject::connect(c, &QLocalSocket::readyRead, c, [c, &tray] {
                const QList<QByteArray> parts = c->readLine().trimmed().split('\t');
                if (!parts.isEmpty() && parts.first() == "show")
                    tray.showWindow(parts.size() > 1 ? QString::fromUtf8(parts.at(1)) : QString());
                c->disconnectFromServer();
            });
            QObject::connect(c, &QLocalSocket::disconnected, c, &QObject::deleteLater);
        }
    });

    if ((parser.isSet(trayOpt) && tray.available()) || parser.isSet(hiddenOpt))
        backend.setActive(false);
    else
        win->show();

    const int rc = app.exec();
    server.close();
    return rc;
}
