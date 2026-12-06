#!/bin/sh
# Take ONE screenshot of a Cadence page through an isolated, headless KWin compositor.
# Never touches the user's desktop, ~/.config, ~/.local or ~/.claude (recipe of
# docs/research/06-toolchain-probes.md, section 6.2). Leaves no process behind.
#
# usage: tools/screenshot.sh OUT.png PAGE [options]
#
#   OUT.png          output file (absolute path recommended)
#   PAGE             overview | week | history | stats | plan | settings
#
#   -s WxH           window size, default 1280x800 (e.g. 600x950 for the handheld panel)
#   -t dark|light    theme, default dark
#   -f FIXTURE_DIR   read the data from a fixture directory (fixtures/<scenario>)
#   -d STATE_DIR     read the real data: a state directory holding the daemon's dashboard.json
#                    (default ~/.local/state/cld-help). Only dashboard.json is copied, read-only,
#                    into a private scratch directory; the pages that query `cld api`
#                    (week, history details, stats, plan, settings) then show their empty state
#                    unless -D is given as well.
#   -D DATA_DIR      with -d: database directory the `cld api` calls read (CLD_HELP_DATA_DIR).
#                    Point it at a COPY of the database, `cld api` may write to it.
#   -c SCROLL        scroll the page before the shot: a pixel offset or "end"
#   -T TAB           tab of the page to show (overview: "plan" = the "Planifier" tab)
#   -k X,Y           click at X,Y (window pixels) after the scroll and before the shot, through the
#                    page's own handlers; may be repeated, each click waits for the page to settle.
#                    With -f, a day switch answers with the scenario's canned week; with -d and
#                    -D it really runs `cld api day-set` on that database.
#   -H X,Y           leave the pointer at X,Y after the clicks, to show the tooltip found there
#
# Environment: CLD_HELP_APP = path of the cld-help binary (default: ./app/build/cld-help, then
# ~/.local/bin/cld-help), CLD_BIN = path of `cld`, TMPDIR = where the private scratch lives.
# CLD_HELP_NO_NOTIFY=1 is always set: no desktop notification is sent.
#
# Examples:
#   tools/screenshot.sh /tmp/a.png overview -f fixtures/overshoot -s 600x950 -t light
#   tools/screenshot.sh /tmp/real.png overview -d ~/.local/state/cld-help
#   tools/screenshot.sh /tmp/plan.png overview -f fixtures/push_weekend -T plan
#   tools/screenshot.sh /tmp/away.png overview -f fixtures/push_weekend -c 470 -k 823,444
set -eu

usage() { sed -n '2,/^set -eu/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//' >&2; exit 2; }
[ $# -ge 2 ] || usage
OUT=$1; PAGE=$2; shift 2
SIZE=1280x800; THEME=dark; FIXTURE=""; STATE=""; DATA=""; SCROLL=""; TAB=""; CLICKS=""; HOVER=""
while getopts "s:t:f:d:D:c:T:k:H:h" o; do
  case $o in
    s) SIZE=$OPTARG ;; t) THEME=$OPTARG ;; f) FIXTURE=$OPTARG ;;
    d) STATE=$OPTARG ;; D) DATA=$OPTARG ;; c) SCROLL=$OPTARG ;; T) TAB=$OPTARG ;;
    k) case $OPTARG in [0-9]*,[0-9]*) CLICKS="$CLICKS $OPTARG" ;; *) echo "click must look like 640,420" >&2; exit 2 ;; esac ;;
    H) case $OPTARG in [0-9]*,[0-9]*) HOVER=$OPTARG ;; *) echo "hover must look like 640,420" >&2; exit 2 ;; esac ;;
    *) usage ;;
  esac
done
case $TAB in ""|today|plan) ;; *) echo "tab must be today or plan" >&2; exit 2 ;; esac
case $PAGE in overview|week|history|stats|plan|settings) ;; *) echo "unknown page: $PAGE" >&2; exit 2 ;; esac
case $THEME in dark|light) ;; *) echo "theme must be dark or light" >&2; exit 2 ;; esac
case $SIZE in [0-9]*x[0-9]*) ;; *) echo "size must look like 1280x800" >&2; exit 2 ;; esac
[ -z "$FIXTURE" ] || [ -z "$STATE" ] || { echo "use -f or -d, not both" >&2; exit 2; }

ROOT=$(cd "$(dirname "$0")/.." && pwd)
APP=${CLD_HELP_APP:-}
if [ -z "$APP" ]; then
  for c in "$ROOT/app/build/cld-help" "$HOME/.local/bin/cld-help"; do [ -x "$c" ] && { APP=$c; break; }; done
fi
[ -n "$APP" ] && [ -x "$APP" ] || { echo "cld-help binary not found (set CLD_HELP_APP)" >&2; exit 1; }
command -v kwin_wayland >/dev/null || { echo "kwin_wayland not found" >&2; exit 1; }

case $OUT in /*) ;; *) OUT=$PWD/$OUT ;; esac
mkdir -p "$(dirname "$OUT")"
[ -z "$FIXTURE" ] || FIXTURE=$(cd "$FIXTURE" && pwd)

ISO=$(mktemp -d "${TMPDIR:-/tmp}/cld-shot.XXXXXX")
trap 'rm -rf "$ISO"' EXIT INT TERM
mkdir -p "$ISO/cfg" "$ISO/state" "$ISO/cache" "$ISO/app-state" "$ISO/app-data" "$ISO/app-cfg" "$ISO/app-cache" "$ISO/run"
chmod 700 "$ISO/run"

if [ -z "$FIXTURE" ]; then
  SRC=${STATE:-$HOME/.local/state/cld-help}
  [ -r "$SRC/dashboard.json" ] || { echo "no dashboard.json in $SRC" >&2; exit 1; }
  cp "$SRC/dashboard.json" "$ISO/app-state/dashboard.json"
fi

W=${SIZE%x*}; H=${SIZE#*x}
[ "$W" -ge 1400 ] || W=1400
[ "$H" -ge 1000 ] || H=1000

{
  echo '#!/bin/sh'
  echo 'unset XDG_CONFIG_HOME XDG_STATE_HOME'
  echo "export XDG_CACHE_HOME='$ISO/app-cache' QT_QPA_PLATFORM=wayland QT_FORCE_STDERR_LOGGING=1"
  echo "export CLD_HELP_NO_NOTIFY=1 CLD_HELP_STATE_DIR='$ISO/app-state' CLD_HELP_CONFIG_DIR='$ISO/app-cfg'"
  echo "export CLD_HELP_DATA_DIR='${DATA:-$ISO/app-data}'"
  [ -z "${CLD_BIN:-}" ] || echo "export CLD_BIN='$CLD_BIN'"
  echo "set -- --screenshot '$OUT' --page '$PAGE' --size '$SIZE' --theme '$THEME'"
  [ -z "$FIXTURE" ] || echo "set -- \"\$@\" --fixture '$FIXTURE'"
  [ -z "$SCROLL" ] || echo "set -- \"\$@\" --scroll '$SCROLL'"
  [ -z "$TAB" ] || echo "set -- \"\$@\" --tab '$TAB'"
  for k in $CLICKS; do echo "set -- \"\$@\" --click '$k'"; done
  [ -z "$HOVER" ] || echo "set -- \"\$@\" --hover '$HOVER'"
  echo "exec timeout -k 2 25 '$APP' \"\$@\""
} > "$ISO/client.sh"
chmod +x "$ISO/client.sh"

rm -f "$OUT"
env XDG_CONFIG_HOME="$ISO/cfg" XDG_STATE_HOME="$ISO/state" XDG_CACHE_HOME="$ISO/cache" XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-$ISO/run}" \
  timeout -k 5 60 kwin_wayland --virtual --no-lockscreen --no-global-shortcuts \
  --socket "cld-shot-$$" --width "$W" --height "$H" --exit-with-session "$ISO/client.sh" 2>&1 \
  | grep -v -E "kf\.globalaccel|render time query|qt\.qpa\.wayland|qt\.qpa\.services|multideck" | tail -15 || true

[ -s "$OUT" ] || { echo "screenshot failed: $OUT was not written" >&2; exit 1; }
echo "$OUT"
