#include "backend.h"
#include "appearance.h"

#include <QCoreApplication>
#include <QDir>
#include <QFile>
#include <QFileInfo>
#include <QJsonDocument>
#include <QJsonObject>
#include <QJsonParseError>
#include <QProcess>
#include <QQmlEngine>
#include <QStandardPaths>
#ifdef Q_OS_MACOS
#include <unistd.h>
#endif

Backend *Backend::s_instance = nullptr;

namespace {
constexpr int kStaleDashboardS = 150;   // older than this: re-run the pipeline ourselves
constexpr int kCliTimeoutMs = 30000;

QVariant parseJson(const QByteArray &bytes, QString *error)
{
    QJsonParseError pe{};
    const QJsonDocument doc = QJsonDocument::fromJson(bytes, &pe);
    if (pe.error != QJsonParseError::NoError) {
        if (error)
            *error = QCoreApplication::translate("Backend", "JSON invalide (%1)").arg(pe.errorString());
        return {};
    }
    return doc.toVariant();
}

QString flagFor(const QString &key)
{
    QString k = key;
    k.replace(QLatin1Char('_'), QLatin1Char('-'));
    return QStringLiteral("--") + k;
}

QString argText(const QVariant &v)
{
    if (v.typeId() == QMetaType::Double) {
        const double d = v.toDouble();
        if (d == static_cast<double>(static_cast<qint64>(d)))
            return QString::number(static_cast<qint64>(d));
        return QString::number(d, 'g', 12);
    }
    if (v.typeId() == QMetaType::Bool)
        return v.toBool() ? QStringLiteral("true") : QStringLiteral("false");
    return v.toString();
}

// Sets a dotted key ("notify.burst") inside a nested QVariantMap.
void setDotted(QVariantMap &root, const QStringList &path, const QVariant &value)
{
    if (path.isEmpty())
        return;
    if (path.size() == 1) {
        root.insert(path.first(), value);
        return;
    }
    QVariantMap child = root.value(path.first()).toMap();
    setDotted(child, path.mid(1), value);
    root.insert(path.first(), child);
}
} // namespace

Backend::Backend(const BackendOptions &opts, QObject *parent)
    : QObject(parent), m_opts(opts), m_lang(opts.language)
{
    s_instance = this;
    if (m_opts.forcedTheme.isEmpty()) {
        m_appearance = new SystemAppearance(this);
        connect(m_appearance, &SystemAppearance::darkChanged, this, &Backend::systemDarkChanged);
    }
    if (!fixtureMode())
        m_cld = findCld();

    m_debounce.setSingleShot(true);
    m_debounce.setInterval(250);
    connect(&m_debounce, &QTimer::timeout, this, &Backend::loadDashboardFile);
    connect(&m_watcher, &QFileSystemWatcher::directoryChanged, this, &Backend::onWatcherEvent);
    connect(&m_watcher, &QFileSystemWatcher::fileChanged, this, &Backend::onWatcherEvent);
    m_tick.setInterval(30000);
    connect(&m_tick, &QTimer::timeout, this, &Backend::tick);

    loadDashboardFile();
    loadConfig();
    rewatch();
    if (!fixtureMode()) {
        const qint64 age = QDateTime::currentSecsSinceEpoch()
                           - m_dashboard.value(QStringLiteral("generated_at")).toLongLong();
        if (m_dashboard.isEmpty() || age > kStaleDashboardS)
            refresh();
        else
            m_loading = false;
        if (m_cld.isEmpty() && m_dashboard.isEmpty())
            setError(tr("Le programme « cld » est introuvable (CLD_BIN, ~/.local/bin, PATH)."));
    } else {
        m_loading = false;
    }
}

Backend::~Backend()
{
    if (s_instance == this)
        s_instance = nullptr;
}

Backend *Backend::create(QQmlEngine *, QJSEngine *)
{
    QQmlEngine::setObjectOwnership(s_instance, QQmlEngine::CppOwnership);
    return s_instance;
}

QString Backend::version() const { return QStringLiteral(CLD_HELP_VERSION); }

QString Backend::findCld() const
{
    const QString env = qEnvironmentVariable("CLD_BIN");
    if (!env.isEmpty() && QFileInfo(env).isExecutable())
        return env;
    const QString sibling = QCoreApplication::applicationDirPath() + QStringLiteral("/cld");
    if (QFileInfo(sibling).isExecutable())
        return sibling;
    const QString local = QDir::homePath() + QStringLiteral("/.local/bin/cld");
    if (QFileInfo(local).isExecutable())
        return local;
    return QStandardPaths::findExecutable(QStringLiteral("cld"));
}

QString Backend::stateDir() const
{
    if (fixtureMode())
        return m_opts.fixtureDir;
    const QString env = qEnvironmentVariable("CLD_HELP_STATE_DIR");
    if (!env.isEmpty())
        return env;
    QString base = qEnvironmentVariable("XDG_STATE_HOME");
    if (base.isEmpty())
        base = QDir::homePath() + QStringLiteral("/.local/state");
    return base + QStringLiteral("/cld-help");
}

double Backend::now() const
{
    if (fixtureMode()) {
        // Frozen clock: the fixture's own time, so screenshots are deterministic.
        return m_dashboard.value(QStringLiteral("generated_at")).toDouble() + 30.0;
    }
    return static_cast<double>(QDateTime::currentSecsSinceEpoch());
}

bool Backend::fresh() const
{
    if (m_dashboard.isEmpty())
        return false;
    const double age = now() - m_dashboard.value(QStringLiteral("generated_at")).toDouble();
    return age < 180 && !stale();
}

bool Backend::stale() const
{
    if (m_dashboard.isEmpty())
        return false;
    const QVariantMap c = m_dashboard.value(QStringLiteral("collector")).toMap();
    return !c.value(QStringLiteral("daemon_running"), true).toBool();
}

bool Backend::closeToTray() const
{
    const QVariantMap gui = m_config.value(QStringLiteral("gui")).toMap();
    return gui.value(QStringLiteral("close_to_tray"), true).toBool();
}

bool Backend::systemDark() const
{
    return m_appearance ? m_appearance->dark() : m_opts.forcedTheme != QLatin1String("light");
}

QString Backend::themeMode() const
{
    const QString t = m_config.value(QStringLiteral("gui")).toMap().value(QStringLiteral("theme")).toString();
    return t == QLatin1String("light") || t == QLatin1String("dark") ? t : QStringLiteral("system");
}

void Backend::setTrayAvailable(bool v)
{
    if (v == m_trayAvailable)
        return;
    m_trayAvailable = v;
    emit trayAvailableChanged();
}

void Backend::setError(const QString &e)
{
    if (e == m_lastError)
        return;
    m_lastError = e;
    emit statusChanged();
}

void Backend::clearError() { setError(QString()); }

void Backend::setPending(int delta)
{
    m_pending += delta;
    emit pendingChanged();
}

// ---------------------------------------------------------------------------------------------
// dashboard snapshot

void Backend::loadDashboardFile()
{
    const QString path = stateDir() + QStringLiteral("/dashboard.json");
    QFile f(path);
    if (!f.open(QIODevice::ReadOnly))
        return;
    const QDateTime mtime = QFileInfo(path).lastModified();
    if (mtime == m_fileMtime && !m_dashboard.isEmpty())
        return;
    QString err;
    const QVariant v = parseJson(f.readAll(), &err);
    if (!v.isValid() || v.typeId() != QMetaType::QVariantMap) {
        // A half-written file cannot happen (atomic rename), so this is a real problem.
        setError(tr("dashboard.json illisible : %1").arg(err));
        return;
    }
    m_fileMtime = mtime;
    const QVariantMap map = v.toMap();
    // After a write (day-set) the app shows the result of its own `cld api dashboard` run; a
    // snapshot the daemon computed just before must not bring the old plan back for a minute.
    if (!fixtureMode() && !m_dashboard.isEmpty()
        && map.value(QStringLiteral("generated_at")).toLongLong()
               < m_dashboard.value(QStringLiteral("generated_at")).toLongLong())
        return;
    applyDashboard(map);
}

void Backend::setLanguage(const QString &lang)
{
    if ((lang != QLatin1String("fr") && lang != QLatin1String("en")) || lang == m_lang)
        return;
    m_lang = lang;
    emit languageChanged(lang);
}

void Backend::applyDashboard(const QVariantMap &map)
{
    // The dashboard carries the language the user configured (cld translates its own texts);
    // a missing field (old snapshot, fixtures) keeps the current one.
    if (!m_opts.languagePinned)
        setLanguage(map.value(QStringLiteral("lang")).toString());
    emit snapshot(map);
    if (!m_active && !m_opts.screenshot && !m_dashboard.isEmpty()) {
        m_pendingDashboard = map;  // QML bindings stay asleep while the window is hidden
        return;
    }
    m_dashboard = map;
    m_pendingDashboard.clear();
    m_loading = false;
    if (m_lastError.startsWith(QStringLiteral("dashboard.json")))
        m_lastError.clear();
    emit dashboardChanged();
    emit statusChanged();
    emit nowChanged();
}

void Backend::onWatcherEvent()
{
    // Directory events also fire for the temp file of the atomic write; debounce them.
    m_debounce.start();
    // A renamed file drops its watch: re-add it.
    const QString file = stateDir() + QStringLiteral("/dashboard.json");
    if (QFileInfo::exists(file) && !m_watcher.files().contains(file))
        m_watcher.addPath(file);
}

void Backend::rewatch()
{
    if (!m_watcher.files().isEmpty())
        m_watcher.removePaths(m_watcher.files());
    if (!m_watcher.directories().isEmpty())
        m_watcher.removePaths(m_watcher.directories());
    if (fixtureMode())
        return;  // fixtures never change
    const QString dir = stateDir();
    if (QFileInfo(dir).isDir())
        m_watcher.addPath(dir);
    const QString file = dir + QStringLiteral("/dashboard.json");
    if (QFileInfo::exists(file))
        m_watcher.addPath(file);
}

void Backend::tick()
{
    emit nowChanged();
    if (fixtureMode())
        return;
    loadDashboardFile();
    const qint64 age = QDateTime::currentSecsSinceEpoch()
                       - m_dashboard.value(QStringLiteral("generated_at")).toLongLong();
    // The daemon is not writing the snapshot: run the pipeline ourselves (cheap, a few ms).
    if ((m_dashboard.isEmpty() || age > kStaleDashboardS) && m_dashboardCall < 0)
        refresh();
}

void Backend::setActive(bool active)
{
    if (active == m_active)
        return;
    m_active = active;
    if (active) {
        if (!m_pendingDashboard.isEmpty()) {
            const QVariantMap p = m_pendingDashboard;
            applyDashboard(p);
        }
        if (!fixtureMode() && !m_opts.screenshot)
            m_tick.start();
        tick();
    } else {
        m_tick.stop();
    }
}

void Backend::refresh()
{
    if (fixtureMode()) {
        m_fileMtime = {};
        loadDashboardFile();
        emit toast(tr("Données de démonstration rechargées"));
        return;
    }
    if (m_cld.isEmpty()) {
        loadDashboardFile();
        if (m_loading) {
            m_loading = false;  // nothing else can bring data: show the empty state, not a skeleton
            emit statusChanged();
        }
        return;
    }
    if (m_dashboardCall >= 0) {
        m_refreshQueued = true;  // the run in flight may predate what has just been written
        return;
    }
    m_refreshQueued = false;
    m_refreshing = true;
    emit statusChanged();
    m_dashboardCall = m_nextId++;
    runCli(m_dashboardCall, QStringLiteral("dashboard"), {QStringLiteral("api"), QStringLiteral("dashboard")});
}

// ---------------------------------------------------------------------------------------------
// API calls

int Backend::call(const QString &method, const QVariantMap &args)
{
    const int id = m_nextId++;
    if (fixtureMode()) {
        setPending(+1);
        QTimer::singleShot(0, this, [this, id, method, args] { answerFixture(id, method, args); });
        return id;
    }
    if (m_cld.isEmpty()) {
        QTimer::singleShot(0, this, [this, id] {
            emit failed(id, tr("Le programme « cld » est introuvable."));
        });
        return id;
    }
    QStringList argv{QStringLiteral("api"), method};
    const QVariantList positional = args.value(QStringLiteral("_")).toList();
    for (const QVariant &p : positional)
        argv << argText(p);
    for (auto it = args.cbegin(); it != args.cend(); ++it) {
        if (it.key() == QLatin1String("_") || !it.value().isValid() || it.value().isNull())
            continue;
        argv << flagFor(it.key()) << argText(it.value());
    }
    runCli(id, method, argv);
    return id;
}

void Backend::runCli(int id, const QString &method, const QStringList &argv)
{
    auto *proc = new QProcess(this);
    proc->setProgram(m_cld);
    proc->setArguments(argv);
    proc->setProcessChannelMode(QProcess::SeparateChannels);
    setPending(+1);
    auto *timeout = new QTimer(proc);
    timeout->setSingleShot(true);
    connect(timeout, &QTimer::timeout, proc, [proc] { proc->kill(); });
    connect(proc, &QProcess::errorOccurred, this, [this, proc, id](QProcess::ProcessError e) {
        if (e != QProcess::FailedToStart)
            return;
        setPending(-1);
        const QString msg = tr("Impossible de lancer cld : %1").arg(proc->errorString());
        if (id == m_dashboardCall) {
            m_dashboardCall = -1;
            m_refreshing = false;
            m_loading = false;
            setError(msg);
        }
        emit failed(id, msg);
        proc->deleteLater();
    });
    connect(proc, &QProcess::finished, this, [this, proc, id, method](int code, QProcess::ExitStatus st) {
        setPending(-1);
        const QByteArray out = proc->readAllStandardOutput();
        proc->deleteLater();
        QString err;
        QVariant v = parseJson(out, &err);
        QString message;
        if (st != QProcess::NormalExit)
            message = tr("cld %1 a été interrompu").arg(method);
        else if (v.typeId() == QMetaType::QVariantMap && v.toMap().contains(QStringLiteral("error")))
            message = v.toMap().value(QStringLiteral("error")).toMap().value(QStringLiteral("message")).toString();
        else if (code != 0)
            message = tr("cld %1 a échoué (code %2)").arg(method).arg(code);
        else if (!v.isValid() && !out.trimmed().isEmpty())
            message = err;
        if (id == m_dashboardCall) {
            m_dashboardCall = -1;
            m_refreshing = false;
            m_loading = false;
            if (message.isEmpty() && v.typeId() == QMetaType::QVariantMap) {
                applyDashboard(v.toMap());
                if (m_lastError.startsWith(QStringLiteral("cld")))
                    setError(QString());
            } else {
                setError(message.isEmpty() ? tr("cld dashboard : réponse vide") : message);
            }
            emit statusChanged();
            if (m_refreshQueued)
                refresh();
            return;
        }
        if (message.isEmpty()) {
            if (method == QLatin1String("config-get") || method == QLatin1String("config-set")) {
                m_config = v.toMap();
                emit configChanged();
                emit closeToTrayChanged();
            }
            emit result(id, v);
            if (method == QLatin1String("day-set")) {
                // `day-set` answers with the new dashboard or with {"ok": true}.
                const QVariantMap answer = v.toMap();
                if (answer.contains(QStringLiteral("engine")))
                    applyDashboard(answer);
                else
                    refresh();
            }
        } else {
            emit failed(id, message);
        }
    });
    timeout->start(kCliTimeoutMs);
    proc->start();
}

void Backend::answerFixture(int id, const QString &method, const QVariantMap &args)
{
    setPending(-1);
    const QDir dir(m_opts.fixtureDir);
    const QVariantList positional = args.value(QStringLiteral("_")).toList();

    // Writes are simulated in memory: fixture files are never modified.
    if (method == QLatin1String("config-set")) {
        if (positional.size() >= 2) {
            QString jerr;
            QVariant val = parseJson(positional.at(1).toString().toUtf8(), &jerr);
            if (!val.isValid())
                val = positional.at(1);
            setDotted(m_config, positional.at(0).toString().split(QLatin1Char('.')), val);
            emit configChanged();
            emit closeToTrayChanged();
        }
        emit result(id, m_config);
        return;
    }
    if (method.startsWith(QLatin1String("calendar-"))) {
        if (!m_fixtureCalendarLoaded) {
            QFile f(dir.filePath(QStringLiteral("calendar-list.json")));
            if (f.open(QIODevice::ReadOnly))
                m_fixtureCalendar = parseJson(f.readAll(), nullptr).toMap().value(QStringLiteral("rows")).toList();
            m_fixtureCalendarLoaded = true;
        }
        if (method == QLatin1String("calendar-add")) {
            int maxId = 0;
            for (const QVariant &r : std::as_const(m_fixtureCalendar))
                maxId = std::max(maxId, r.toMap().value(QStringLiteral("id")).toInt());
            QVariantMap row{{QStringLiteral("id"), maxId + 1},
                            {QStringLiteral("start_ts"), args.value(QStringLiteral("from"))},
                            {QStringLiteral("end_ts"), args.value(QStringLiteral("to"))},
                            {QStringLiteral("regime"), args.value(QStringLiteral("regime"))},
                            {QStringLiteral("label"), args.value(QStringLiteral("label"))}};
            m_fixtureCalendar.append(row);
        } else if (method == QLatin1String("calendar-remove") && !positional.isEmpty()) {
            const int rid = positional.first().toInt();
            for (qsizetype i = m_fixtureCalendar.size() - 1; i >= 0; --i)
                if (m_fixtureCalendar.at(i).toMap().value(QStringLiteral("id")).toInt() == rid)
                    m_fixtureCalendar.removeAt(i);
        }
        emit result(id, QVariantMap{{QStringLiteral("rows"), m_fixtureCalendar}});
        return;
    }
    if (method.startsWith(QLatin1String("reset-"))) {
        // Held limit resets, simulated like the calendar: add, remove, mark used.
        if (!m_fixtureResetsLoaded) {
            QFile f(dir.filePath(QStringLiteral("reset-list.json")));
            if (f.open(QIODevice::ReadOnly))
                m_fixtureResets = parseJson(f.readAll(), nullptr).toMap().value(QStringLiteral("rows")).toList();
            m_fixtureResetsLoaded = true;
        }
        const qint64 nowS = static_cast<qint64>(now());
        if (method == QLatin1String("reset-add")) {
            int maxId = 0;
            for (const QVariant &r : std::as_const(m_fixtureResets))
                maxId = std::max(maxId, r.toMap().value(QStringLiteral("id")).toInt());
            const QString raw = args.value(QStringLiteral("kind")).toString();
            const bool weekly = raw == QLatin1String("weekly");
            const QString kind = weekly ? raw : QStringLiteral("scoped:") + raw;
            const QString label = weekly ? tr("Reset hebdomadaire")
                                         : QStringLiteral("Reset ") + raw.left(1).toUpper() + raw.mid(1);
            const QVariant expires = args.contains(QStringLiteral("expires"))
                ? QVariant(args.value(QStringLiteral("expires")).toLongLong()) : QVariant();
            const int count = std::clamp(args.value(QStringLiteral("count"), 1).toInt(), 1, 20);
            for (int i = 0; i < count; ++i)
                m_fixtureResets.append(QVariantMap{{QStringLiteral("id"), ++maxId},
                                                   {QStringLiteral("kind"), kind},
                                                   {QStringLiteral("label"), label},
                                                   {QStringLiteral("expires_at"), expires},
                                                   {QStringLiteral("created_at"), nowS},
                                                   {QStringLiteral("used_at"), QVariant()},
                                                   {QStringLiteral("planned_day"), QVariant()},
                                                   {QStringLiteral("state"), QStringLiteral("available")}});
        } else if (!positional.isEmpty()) {
            const int rid = positional.first().toInt();
            for (qsizetype i = m_fixtureResets.size() - 1; i >= 0; --i) {
                QVariantMap row = m_fixtureResets.at(i).toMap();
                if (row.value(QStringLiteral("id")).toInt() != rid)
                    continue;
                if (method == QLatin1String("reset-remove")) {
                    m_fixtureResets.removeAt(i);
                } else if (method == QLatin1String("reset-plan")) {
                    const QString day = args.value(QStringLiteral("date")).toString();
                    row[QStringLiteral("planned_day")] = day == QLatin1String("none") || day.isEmpty() ? QVariant() : QVariant(day);
                    m_fixtureResets[i] = row;
                } else if (method == QLatin1String("reset-use")) {
                    row[QStringLiteral("used_at")] = nowS;
                    row[QStringLiteral("state")] = QStringLiteral("used");
                    m_fixtureResets[i] = row;
                }
            }
        }
        emit result(id, QVariantMap{{QStringLiteral("rows"), m_fixtureResets}});
        return;
    }
    if (method == QLatin1String("config-get") && !m_config.isEmpty()) {
        emit result(id, m_config);
        return;
    }
    if (method == QLatin1String("day-set")) {
        // The answer is day-set.json; the "recomputed" dashboard is the canned week of the
        // requested mode (dashboard.<mode>.json, else the scenario itself), whatever the day.
        QVariant answer = QVariantMap{{QStringLiteral("ok"), true}};
        QFile af(dir.filePath(QStringLiteral("day-set.json")));
        if (af.open(QIODevice::ReadOnly))
            answer = parseJson(af.readAll(), nullptr);
        QVariantMap week;
        for (const QString &name : {QStringLiteral("dashboard.%1.json").arg(args.value(QStringLiteral("mode")).toString()),
                                    QStringLiteral("dashboard.json")}) {
            QFile f(dir.filePath(name));
            if (f.open(QIODevice::ReadOnly))
                week = parseJson(f.readAll(), nullptr).toMap();
            if (!week.isEmpty())
                break;
        }
        emit result(id, answer);
        if (!week.isEmpty())
            applyDashboard(week);
        emit toast(tr("Mode démonstration : semaine d'exemple, le jour choisi n'est pas pris en compte."));
        return;
    }

    // Variant file first (breakdown.project.json, forecast-log.<end>.json), then <method>.json.
    QStringList candidates;
    for (const char *k : {"by", "bucket", "window_end"}) {
        const QVariant v = args.value(QLatin1String(k));
        if (v.isValid())
            candidates << QStringLiteral("%1.%2.json").arg(method, argText(v));
    }
    candidates << method + QStringLiteral(".json");
    for (const QString &name : std::as_const(candidates)) {
        QFile f(dir.filePath(name));
        if (!f.open(QIODevice::ReadOnly))
            continue;
        QString err;
        const QVariant v = parseJson(f.readAll(), &err);
        if (!v.isValid()) {
            emit failed(id, tr("%1 : %2").arg(name, err));
            return;
        }
        emit result(id, v);
        return;
    }
    emit failed(id, tr("Pas de fixture pour « %1 »").arg(method));
}

void Backend::loadConfig()
{
    if (fixtureMode()) {
        QFile f(QDir(m_opts.fixtureDir).filePath(QStringLiteral("config-get.json")));
        if (f.open(QIODevice::ReadOnly))
            m_config = parseJson(f.readAll(), nullptr).toMap();
        return;
    }
    if (!m_cld.isEmpty())
        call(QStringLiteral("config-get"));  // the finished handler stores it in m_config
}

int Backend::setDayMode(const QString &isoDate, const QString &mode)
{
    return call(QStringLiteral("day-set"),
                {{QStringLiteral("date"), isoDate}, {QStringLiteral("mode"), mode}});
}

void Backend::setConfig(const QString &key, const QVariant &value)
{
    // Strings go as-is (`config-set plan max`), everything else as JSON (`3.5`, `true`, `[8,17]`).
    QString text;
    if (value.typeId() == QMetaType::QString)
        text = value.toString();
    else
        text = QString::fromUtf8(QJsonDocument::fromVariant(QVariantList{value}).toJson(QJsonDocument::Compact))
                   .mid(1)
                   .chopped(1);
    call(QStringLiteral("config-set"), {{QStringLiteral("_"), QVariantList{key, text}}});
}

// ---------------------------------------------------------------------------------------------
// actions

void Backend::startCollector()
{
    if (fixtureMode()) {
        emit toast(tr("Mode démonstration : le collecteur n'est pas démarré."));
        return;
    }
#ifdef Q_OS_MACOS
    // LaunchAgent written by packaging/install.sh: start it, or load it first when it was
    // unloaded (launchctl bootout, or a login without it).
    const QString label = QStringLiteral("io.github.lightzirconite.cld-help");
    const QString domain = QStringLiteral("gui/%1").arg(getuid());
    const QString plist = QDir::homePath() + QStringLiteral("/Library/LaunchAgents/") + label + QStringLiteral(".plist");
    const QString script = QStringLiteral("launchctl kickstart \"$1/$2\" 2>/dev/null || launchctl bootstrap \"$1\" \"$3\"");
    const bool ok = QProcess::startDetached(QStringLiteral("/bin/sh"),
                                            {QStringLiteral("-c"), script, QStringLiteral("sh"), domain, label, plist});
    const QString tool = QStringLiteral("launchctl");
#else
    const bool ok = QProcess::startDetached(QStringLiteral("systemctl"),
                                            {QStringLiteral("--user"), QStringLiteral("start"),
                                             QStringLiteral("cld-help.service")});
    const QString tool = QStringLiteral("systemctl");
#endif
    emit toast(ok ? tr("Démarrage du collecteur…")
                  : tr("Impossible de lancer %1.").arg(tool));
    QTimer::singleShot(4000, this, &Backend::refresh);
}

void Backend::exportData()
{
    const QString dir = QStandardPaths::writableLocation(QStandardPaths::DocumentsLocation)
                        + QStringLiteral("/Cadence-export-")
                        + QDate::currentDate().toString(Qt::ISODate);
    if (fixtureMode() || m_cld.isEmpty()) {
        emit toast(fixtureMode() ? tr("Mode démonstration : rien n'a été exporté.")
                                 : tr("Le programme « cld » est introuvable."));
        return;
    }
    auto *proc = new QProcess(this);
    connect(proc, &QProcess::finished, this, [this, proc, dir](int code, QProcess::ExitStatus) {
        emit toast(code == 0 ? tr("Exporté dans %1").arg(dir)
                             : tr("L'export a échoué (code %1)").arg(code));
        proc->deleteLater();
    });
    proc->start(m_cld, {QStringLiteral("export"), QStringLiteral("--format"), QStringLiteral("csv"),
                        QStringLiteral("--out"), dir});
}
