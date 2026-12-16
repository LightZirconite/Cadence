// Backend: the single bridge between QML and the `cld` core (or a fixture directory).
#pragma once

#include <QDateTime>
#include <QFileSystemWatcher>
#include <QHash>
#include <QObject>
#include <QTimer>
#include <QVariantMap>
#include <QtQml/qqmlregistration.h>

class QProcess;
class SystemAppearance;
class QQmlEngine;
class QJSEngine;

struct BackendOptions {
    QString fixtureDir;      // non-empty = fixture mode
    QString forcedTheme;     // "", "dark", "light"
    QString initialPage;     // overview, week, history, stats, plan, settings
    QString initialTab;      // tab of the initial page ("plan" = the overview's "Planifier" tab)
    bool animations = true;  // false in screenshot mode
    bool screenshot = false;
    QString language = QStringLiteral("fr");  // initial UI language, "fr" or "en"
    bool languagePinned = false;              // CADENCE_LANG set: the dashboard cannot change it
};

class Backend : public QObject
{
    Q_OBJECT
    QML_ELEMENT
    QML_SINGLETON

    Q_PROPERTY(QVariantMap dashboard READ dashboard NOTIFY dashboardChanged)
    Q_PROPERTY(bool hasData READ hasData NOTIFY dashboardChanged)
    Q_PROPERTY(bool loading READ loading NOTIFY statusChanged)
    Q_PROPERTY(bool fresh READ fresh NOTIFY statusChanged)
    Q_PROPERTY(bool stale READ stale NOTIFY statusChanged)
    Q_PROPERTY(QString lastError READ lastError NOTIFY statusChanged)
    Q_PROPERTY(bool cldAvailable READ cldAvailable CONSTANT)
    Q_PROPERTY(bool fixtureMode READ fixtureMode CONSTANT)
    Q_PROPERTY(double now READ now NOTIFY nowChanged)
    Q_PROPERTY(int pending READ pending NOTIFY pendingChanged)
    Q_PROPERTY(bool animations READ animations CONSTANT)
    Q_PROPERTY(QString forcedTheme READ forcedTheme CONSTANT)
    /// The desktop is in dark mode (followed live; see appearance.h).
    Q_PROPERTY(bool systemDark READ systemDark NOTIFY systemDarkChanged)
    /// The theme chosen in the settings: "system" (default), "light" or "dark".
    Q_PROPERTY(QString themeMode READ themeMode NOTIFY configChanged)
    Q_PROPERTY(QString initialPage READ initialPage CONSTANT)
    Q_PROPERTY(QString initialTab READ initialTab CONSTANT)
    Q_PROPERTY(bool trayAvailable READ trayAvailable NOTIFY trayAvailableChanged)
    Q_PROPERTY(bool closeToTray READ closeToTray NOTIFY closeToTrayChanged)
    Q_PROPERTY(QVariantMap config READ config NOTIFY configChanged)
    Q_PROPERTY(bool refreshing READ refreshing NOTIFY statusChanged)
    Q_PROPERTY(QString version READ version CONSTANT)
    Q_PROPERTY(QString language READ language NOTIFY languageChanged)

public:
    explicit Backend(const BackendOptions &opts, QObject *parent = nullptr);
    ~Backend() override;

    static Backend *instance() { return s_instance; }
    static Backend *create(QQmlEngine *, QJSEngine *);

    QVariantMap dashboard() const { return m_dashboard; }
    bool hasData() const { return !m_dashboard.isEmpty(); }
    bool loading() const { return m_dashboard.isEmpty() && m_loading; }
    bool fresh() const;
    bool stale() const;
    QString lastError() const { return m_lastError; }
    bool cldAvailable() const { return !m_cld.isEmpty(); }
    bool fixtureMode() const { return !m_opts.fixtureDir.isEmpty(); }
    double now() const;
    int pending() const { return m_pending; }
    bool animations() const { return m_opts.animations; }
    QString forcedTheme() const { return m_opts.forcedTheme; }
    bool systemDark() const;
    QString themeMode() const;
    QString initialPage() const { return m_opts.initialPage; }
    QString initialTab() const { return m_opts.initialTab; }
    bool trayAvailable() const { return m_trayAvailable; }
    void setTrayAvailable(bool v);
    bool closeToTray() const;
    QVariantMap config() const { return m_config; }
    bool refreshing() const { return m_refreshing; }
    QString version() const;
    QString language() const { return m_lang; }
    /// Switches the UI language ("fr"/"en"); anything else is ignored.
    void setLanguage(const QString &lang);

    /// Starts `cld api <method> …` (or reads the fixture) and answers with result()/failed().
    /// `args`: {from: 123, by: "project", _: ["positional", …]}; keys map to `--key value`.
    Q_INVOKABLE int call(const QString &method, const QVariantMap &args = {});
    /// Re-runs the pipeline (`cld api dashboard`) and reloads the snapshot.
    Q_INVOKABLE void refresh();
    Q_INVOKABLE void startCollector();
    Q_INVOKABLE void exportData();
    /// Writes one configuration key (`cld api config-set KEY VALUE`), VALUE as JSON text.
    Q_INVOKABLE void setConfig(const QString &key, const QVariant &value);
    /// Marks one local day "normal", "intense" or "away" (`cld api day-set --date --mode`), then
    /// reloads the dashboard: the plan, the budgets and the forecast all depend on it. Answers
    /// with result()/failed() like call().
    Q_INVOKABLE int setDayMode(const QString &isoDate, const QString &mode);
    Q_INVOKABLE void clearError();

    /// Window visibility drives the watchers and timers (nothing runs for the UI while hidden).
    void setActive(bool active);
    QString stateDir() const;

signals:
    void dashboardChanged();
    void statusChanged();
    void nowChanged();
    void pendingChanged();
    void trayAvailableChanged();
    void closeToTrayChanged();
    void systemDarkChanged();
    void configChanged();
    void languageChanged(const QString &lang);
    void result(int requestId, const QVariant &data);
    void failed(int requestId, const QString &message);
    void toast(const QString &message);
    /// Emitted for every parsed snapshot, also while hidden (the tray listens to it).
    void snapshot(const QVariantMap &dashboard);

private:
    void loadDashboardFile();
    void applyDashboard(const QVariantMap &map);
    void onWatcherEvent();
    void tick();
    void rewatch();
    void runCli(int id, const QString &method, const QStringList &argv);
    void answerFixture(int id, const QString &method, const QVariantMap &args);
    void setPending(int delta);
    void setError(const QString &e);
    void loadConfig();
    QString findCld() const;

    static Backend *s_instance;
    BackendOptions m_opts;
    QString m_cld;
    QString m_lang;
    QVariantMap m_dashboard;
    QVariantMap m_pendingDashboard;  // parsed while hidden, applied on show
    QVariantMap m_config;
    QVariantList m_fixtureCalendar;
    bool m_fixtureCalendarLoaded = false;
    QVariantList m_fixtureResets;
    bool m_fixtureResetsLoaded = false;
    QString m_lastError;
    SystemAppearance *m_appearance = nullptr;  // null when the theme is forced (screenshots)
    QFileSystemWatcher m_watcher;
    QTimer m_debounce;
    QTimer m_tick;  // 30 s fallback + clock for relative times, visible only
    QDateTime m_fileMtime;
    int m_nextId = 1;
    int m_pending = 0;
    int m_dashboardCall = -1;
    bool m_refreshQueued = false;  // a write finished while a dashboard run was in flight
    bool m_loading = true;
    bool m_active = false;
    bool m_trayAvailable = false;
    bool m_refreshing = false;
};
