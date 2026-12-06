import QtQuick
import Cadence

// One `cld api` request bound to QML: set method/args, read data/loading/error.
QtObject {
    id: q
    property string method: ""
    property var args: ({})
    property bool auto: true
    /// Re-run when a new dashboard snapshot arrives (the page stays live while visible).
    property bool followDashboard: true
    property var data: null
    property bool loading: false
    property string error: ""
    property int _id: -1
    property real _gen: -1
    signal done()

    function run() {
        if (!method.length) return
        loading = true
        error = ""
        _id = Backend.call(method, args)
    }
    onArgsChanged: if (auto && _ready) run()
    property bool _ready: false
    Component.onCompleted: { _ready = true; _gen = Backend.dashboard.generated_at || 0; if (auto) run() }

    property Connections _c: Connections {
        target: Backend
        function onResult(id, d) { if (id === q._id) { q.data = d; q.loading = false; q.done() } }
        function onFailed(id, m) { if (id === q._id) { q.error = m; q.loading = false } }
        function onDashboardChanged() {
            const g = Backend.dashboard.generated_at || 0
            if (q.followDashboard && q.auto && g !== q._gen) { q._gen = g; q.run() }
        }
    }
}
