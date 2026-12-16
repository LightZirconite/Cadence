#!/usr/bin/env bash
# Installation de Cadence (cld-help) pour l'utilisateur courant. Idempotent, jamais de sudo.
#
#   packaging/install.sh [--dry-run] [--skip-build] [--prebuilt] [--channel dev|release|source]
#                        [--no-plugin] [--no-service] [--no-autostart] [--no-auto-update]
#
# --prebuilt   installe les binaires d'une archive de version (bin/cld, et app/ ou cld-help.app,
#              à côté de ce dossier packaging/) au lieu de compiler. C'est ce que fait install.sh
#              à la racine du dépôt après avoir téléchargé l'archive.
# --channel    d'où vient l'installation, pour les mises à jour : release (archive), source (clone
#              géré par install.sh) ou dev (cette copie de travail : pas de mise à jour
#              automatique ; c'est le défaut).
#
# Linux, tout sous ~/.local et ~/.config :
#   binaires        ~/.local/bin/cld  ~/.local/bin/cld-help
#                   (--prebuilt : cld-help lance ~/.local/share/cld-help/app/<version>, Qt inclus)
#   lanceur, icônes ~/.local/share/applications/cld-help.desktop, hicolor cld-help.svg
#   service         ~/.config/systemd/user/cld-help.service  (cld daemon)
#   autostart       ~/.config/autostart/cld-help.desktop      (cld-help --tray)
# macOS :
#   application     ~/Applications/Cadence.app
#   binaires        ~/.local/bin/cld  ~/.local/bin/cld-help (script qui lance Cadence.app)
#   service         ~/Library/LaunchAgents/io.github.lightzirconite.cld-help.plist       (cld daemon)
#   autostart       ~/Library/LaunchAgents/io.github.lightzirconite.cld-help.tray.plist  (--tray)
# Les deux :
#   plugin Claude   ~/.local/share/cld-help/claude  (marketplace « cadence », plugin cld-help)
#   données         ~/.local/share/cld-help  ~/.local/state/cld-help  ~/.config/cld-help
#   mises à jour    ~/.local/share/cld-help/update.sh (install.sh), ~/.config/cld-help/install.conf,
#                   vérification quotidienne : Linux ~/.config/systemd/user/cld-help-update.timer,
#                   macOS ~/Library/LaunchAgents/io.github.lightzirconite.cld-help.update.plist
#   désinstallation ~/.local/share/cld-help/uninstall.sh
#
# CLD_HELP_OS=Darwin force la branche macOS (pour la tester avec --dry-run sous Linux).
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
PKG="$ROOT/packaging"

DRY=0 BUILD=1 PREBUILT=0 PLUGIN=1 SERVICE=1 AUTOSTART=1 AUTO_UPDATE=1 CHANNEL=dev
# Set by install.sh when it updates an existing installation (daily check, `cld update`).
UPDATING=${CLD_HELP_UPDATING:-0}
while (($#)); do
  case "$1" in
    --dry-run) DRY=1 ;;
    --skip-build) BUILD=0 ;;
    --prebuilt) PREBUILT=1 BUILD=0 ;;
    --channel)
      [[ $# -ge 2 ]] || { echo "--channel attend dev, release ou source" >&2; exit 2; }
      CHANNEL=$2
      shift
      ;;
    --channel=*) CHANNEL=${1#*=} ;;
    --no-plugin) PLUGIN=0 ;;
    --no-service) SERVICE=0 ;;
    --no-autostart) AUTOSTART=0 ;;
    --no-auto-update) AUTO_UPDATE=0 ;;
    -h | --help)
      awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 { exit }' "${BASH_SOURCE[0]}"
      exit 0
      ;;
    *)
      echo "Option inconnue : $1 (voir --help)" >&2
      exit 2
      ;;
  esac
  shift
done
case $CHANNEL in
  dev | release | source) ;;
  *)
    echo "--channel attend dev, release ou source (reçu : $CHANNEL)" >&2
    exit 2
    ;;
esac

DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
CONFIG_HOME="${XDG_CONFIG_HOME:-$HOME/.config}"
STATE_HOME="${XDG_STATE_HOME:-$HOME/.local/state}"
BIN_DIR="$HOME/.local/bin"
APP_DATA="$DATA_HOME/cld-help"
PLUGIN_DIR="$APP_DATA/claude"
MARKETPLACE="cadence"
PLUGIN_ID="cld-help@$MARKETPLACE"
TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
APP_BUILD_DIR="$TARGET_DIR/app-build"

# Darwin = macOS ; tout le reste suit le chemin Linux. CLD_HELP_OS sert de point d'essai : avec
# CLD_HELP_OS=Darwin et --dry-run, la branche macOS se simule sous Linux.
OS=${CLD_HELP_OS:-$(uname -s)}
MACOS=0
[[ $OS == Darwin ]] && MACOS=1
MAC_PKG="$PKG/macos"
APPS_DIR="$HOME/Applications"
APP_BUNDLE="$APPS_DIR/Cadence.app"
APP_EXEC="$APP_BUNDLE/Contents/MacOS/cld-help"
LAUNCH_AGENTS="$HOME/Library/LaunchAgents"
AGENT_LABEL="io.github.lightzirconite.cld-help"
TRAY_LABEL="$AGENT_LABEL.tray"
UPDATE_LABEL="$AGENT_LABEL.update"
UPDATE_SCRIPT="$APP_DATA/update.sh"
INSTALL_CONF="$CONFIG_HOME/cld-help/install.conf"

info() { printf '\033[1m==>\033[0m %s\n' "$*"; }
note() { printf '    %s\n' "$*"; }
warn() { printf '\033[33mAttention :\033[0m %s\n' "$*" >&2; }
die() {
  printf '\033[31mErreur :\033[0m %s\n' "$*" >&2
  exit 1
}

# run CMD ARGS...: executes, or only prints in --dry-run.
run() {
  if ((DRY)); then
    printf '    [dry-run] %s\n' "$*"
  else
    "$@"
  fi
}

# put_file SRC DST MODE: atomic copy (the destination may be a running binary).
put_file() {
  local src=$1 dst=$2 mode=$3
  if ((DRY)); then
    printf '    [dry-run] installer %s -> %s (%s)\n' "$src" "$dst" "$mode"
    return 0
  fi
  mkdir -p "$(dirname "$dst")"
  install -m "$mode" "$src" "$dst.new.$$"
  mv -f "$dst.new.$$" "$dst"
}

# put_text DST MODE: atomic write of stdin.
put_text() {
  local dst=$1 mode=$2
  if ((DRY)); then
    printf '    [dry-run] écrire %s (%s)\n' "$dst" "$mode"
    cat >/dev/null
    return 0
  fi
  mkdir -p "$(dirname "$dst")"
  cat >"$dst.new.$$"
  chmod "$mode" "$dst.new.$$"
  mv -f "$dst.new.$$" "$dst"
}

have() { command -v "$1" >/dev/null 2>&1; }

# Value for a desktop-entry Exec= line: quoted when the path has spaces.
exec_path() {
  case "$1" in
    *' '*) printf '"%s"' "$1" ;;
    *) printf '%s' "$1" ;;
  esac
}

# put_bundle SRC DST: copy of an app bundle next to DST, then swap (macOS).
put_bundle() {
  local src=$1 dst=$2 tmp
  if ((DRY)); then
    printf '    [dry-run] copier %s -> %s (ditto, ou cp -R)\n' "$src" "$dst"
    return 0
  fi
  tmp="$dst.new.$$"
  mkdir -p "$(dirname "$dst")"
  rm -rf "$tmp"
  if have ditto; then
    ditto "$src" "$tmp"
  else
    cp -R "$src" "$tmp"
  fi
  rm -rf "$dst"
  mv "$tmp" "$dst"
}

# sh_quote STR: STR as one single-quoted POSIX sh word.
sh_quote() { printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"; }

# render_plist TEMPLATE NAME VALUE...: TEMPLATE with each @NAME@ replaced by VALUE, XML-escaped.
render_plist() {
  local tpl=$1 val args
  args=()
  shift
  while (($# >= 2)); do
    val=$(printf '%s' "$2" | sed -e 's/&/\&amp;/g' -e 's/</\&lt;/g' -e 's/>/\&gt;/g')
    val=$(printf '%s' "$val" | sed -e 's/[\\|&]/\\&/g')
    args+=(-e "s|@$1@|$val|g")
    shift 2
  done
  sed "${args[@]}" "$tpl"
}

# launchd_bootstrap PLIST: loads a LaunchAgent (macOS). Right after a bootout, bootstrap can fail
# with "Input/output error" for a moment: retry.
launchd_bootstrap() {
  local plist=$1 uid try=1
  uid=$(id -u)
  if ((DRY)); then
    printf '    [dry-run] launchctl bootstrap gui/%s %s (jusqu'\''à 5 essais)\n' "$uid" "$plist"
    return 0
  fi
  until launchctl bootstrap "gui/$uid" "$plist" 2>/dev/null; do
    if ((try >= 4)); then
      # Last try: let launchctl's own error message through.
      launchctl bootstrap "gui/$uid" "$plist" || die "launchctl bootstrap a échoué pour $plist"
      break
    fi
    try=$((try + 1))
    sleep 1
  done
}

# ---------------------------------------------------------------------------------------------
[[ -f "$PKG/cld-help.service" && -f "$ROOT/install.sh" ]] || die "racine du projet introuvable ($ROOT)."
if ((PREBUILT)); then
  [[ -f "$ROOT/VERSION" && -x "$ROOT/bin/cld" ]] || die "--prebuilt : ce dossier n'est pas une archive de version ($ROOT/VERSION, $ROOT/bin/cld)."
else
  [[ -f "$ROOT/Cargo.toml" ]] || die "sources introuvables ($ROOT/Cargo.toml) ; pour une archive de version, utiliser --prebuilt."
fi
if ((MACOS)); then
  [[ -f "$MAC_PKG/$AGENT_LABEL.plist" && -f "$MAC_PKG/$TRAY_LABEL.plist" ]] ||
    die "modèles launchd introuvables dans $MAC_PKG."
fi
((DRY)) && info "Mode simulation (--dry-run) : rien n'est modifié."

# ---------------------------------------------------------------------------------------------
# 1. Prérequis
# ---------------------------------------------------------------------------------------------
info "Vérification des outils"
missing=()
if ((BUILD)); then
  for t in cargo cmake ninja; do have "$t" || missing+=("$t"); done
fi
# During an update the plugin files are refreshed even without `claude` on PATH (a scheduled job
# has a short PATH): only the `claude plugin` commands are skipped.
PLUGIN_CLI=1
if ((PLUGIN)) && ! have claude; then
  if ((UPDATING)); then PLUGIN_CLI=0; else missing+=("claude (ou utiliser --no-plugin)"); fi
fi
if ((MACOS)); then
  ((SERVICE)) && { have launchctl || missing+=("launchctl (ou utiliser --no-service)"); }
else
  ((SERVICE)) && { have systemctl || missing+=("systemctl (ou utiliser --no-service)"); }
fi
if ((${#missing[@]})); then
  if ((MACOS)); then
    note "Sur macOS : brew install qtbase qtdeclarative qttools cmake ninja ; Rust (cargo) via https://rustup.rs"
  fi
  if ((DRY)); then
    warn "outils absents : ${missing[*]} (l'installation réelle échouerait)"
  else
    die "outils absents : ${missing[*]}"
  fi
else
  note "ok"
fi

# ---------------------------------------------------------------------------------------------
# 2. Compilation
# ---------------------------------------------------------------------------------------------
CLD_SRC="$TARGET_DIR/release/cld"
APP_SRC=""
if ((PREBUILT)); then
  info "Binaires précompilés ($(cat "$ROOT/VERSION"))"
  CLD_SRC="$ROOT/bin/cld"
elif ((BUILD)); then
  info "Compilation du collecteur (cargo build --release -p cld-core)"
  run bash -c "cd '$ROOT' && cargo build --release -p cld-core"
  info "Compilation de l'application (CMake + Ninja)"
  cmake_args=(-S "$ROOT/app" -B "$APP_BUILD_DIR" -G Ninja -DCMAKE_BUILD_TYPE=Release)
  # macOS: the Homebrew Qt modules (qtbase, qtdeclarative…) are linked into the Homebrew prefix;
  # point CMake at it explicitly, whatever PATH this shell has.
  if ((MACOS)) && have brew; then
    brew_prefix=$(brew --prefix 2>/dev/null || true)
    if [[ -n $brew_prefix && -d $brew_prefix ]]; then cmake_args+=("-DCMAKE_PREFIX_PATH=$brew_prefix"); fi
  fi
  run cmake "${cmake_args[@]}"
  run cmake --build "$APP_BUILD_DIR"
else
  info "Compilation ignorée (--skip-build)"
fi

find_app() {
  local d f
  for d in "$APP_BUILD_DIR" "$APP_BUILD_DIR/bin" "$ROOT/app/build" "$ROOT/app/build/bin"; do
    f="$d/cld-help"
    if [[ -f $f && -x $f ]]; then
      printf '%s' "$f"
      return 0
    fi
  done
  return 1
}
# macOS: CMake produces an app bundle, cld-help.app/Contents/MacOS/cld-help.
find_bundle() {
  local d f
  for d in "$APP_BUILD_DIR" "$APP_BUILD_DIR/bin" "$ROOT/app/build" "$ROOT/app/build/bin"; do
    f="$d/cld-help.app"
    if [[ -d $f && -f $f/Contents/MacOS/cld-help && -x $f/Contents/MacOS/cld-help ]]; then
      printf '%s' "$f"
      return 0
    fi
  done
  return 1
}
if ((PREBUILT && MACOS)); then
  APP_SRC="$ROOT/cld-help.app"
  [[ -x $APP_SRC/Contents/MacOS/cld-help ]] || die "application absente de l'archive : $APP_SRC"
elif ((PREBUILT)); then
  # Linux: a directory with bin/cld-help and the Qt it was built with (lib, plugins, qml).
  APP_SRC="$ROOT/app"
  [[ -x $APP_SRC/bin/cld-help ]] || die "application absente de l'archive : $APP_SRC/bin/cld-help"
elif ((MACOS)); then
  APP_SRC=$(find_bundle || true)
  if ((DRY)) && [[ -z $APP_SRC ]]; then APP_SRC="$APP_BUILD_DIR/cld-help.app"; fi
else
  APP_SRC=$(find_app || true)
  if ((DRY)) && [[ -z $APP_SRC ]]; then APP_SRC="$APP_BUILD_DIR/cld-help"; fi
fi

# The version being installed, recorded in install.conf for the updater.
if ((PREBUILT)); then
  VERSION=$(cat "$ROOT/VERSION")
elif [[ -x $CLD_SRC ]]; then
  VERSION=$("$CLD_SRC" --version | awk '{print $NF}')
else
  VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/crates/cld-core/Cargo.toml" | head -n 1)
fi

if ((!DRY)); then
  [[ -x $CLD_SRC ]] || die "binaire introuvable : $CLD_SRC (lancez sans --skip-build)."
  if ((MACOS)); then
    [[ -n $APP_SRC ]] || die "application cld-help.app introuvable sous $APP_BUILD_DIR (lancez sans --skip-build)."
  else
    [[ -n $APP_SRC ]] || die "binaire cld-help introuvable sous $APP_BUILD_DIR (lancez sans --skip-build)."
  fi
elif [[ ! -x $CLD_SRC ]]; then
  note "(le binaire $CLD_SRC n'existe pas encore ; normal en simulation)"
fi

# ---------------------------------------------------------------------------------------------
# 3. Binaires, lanceur, icônes
# ---------------------------------------------------------------------------------------------
if ((MACOS)); then
  info "Installation de l'application dans $APPS_DIR"
  # An update replaces the bundle under a running app, which may still load files from it: the
  # app is stopped first and started again (tray icon) once the new bundle is in place.
  was_running=0
  if ((UPDATING && !DRY)) && pgrep -x cld-help >/dev/null 2>&1; then
    was_running=1
    pkill -x cld-help 2>/dev/null || true
    sleep 1
  fi
  put_bundle "$APP_SRC" "$APP_BUNDLE"
  # A download through a browser marks the files; Gatekeeper would then refuse the unsigned app.
  if ((!DRY)) && have xattr; then xattr -dr com.apple.quarantine "$APP_BUNDLE" 2>/dev/null || true; fi
  if ((was_running)); then
    note "relance de Cadence (icône de la barre des menus)"
    open -g "$APP_BUNDLE" --args --tray 2>/dev/null || true
  fi

  info "Installation des binaires dans $BIN_DIR"
  put_file "$CLD_SRC" "$BIN_DIR/cld" 755
  # A wrapper rather than a symlink, so the executable always runs from inside its bundle.
  {
    printf '#!/bin/sh\n'
    printf '# Généré par packaging/install.sh : lance Cadence.app.\n'
    printf 'exec %s "$@"\n' "$(sh_quote "$APP_EXEC")"
  } | put_text "$BIN_DIR/cld-help" 755
elif ((PREBUILT)); then
  # One directory per version: a running app keeps loading Qt plugins from its own, which an
  # update leaves in place (the two latest versions are kept).
  APP_DIR="$APP_DATA/app/$VERSION"
  info "Installation de l'application dans $APP_DIR"
  put_bundle "$APP_SRC" "$APP_DIR"
  if ((DRY)); then
    printf '    [dry-run] garder les deux dernières versions sous %s\n' "$APP_DATA/app"
  else
    # shellcheck disable=SC2012 # version directories: plain names
    ls -1t "$APP_DATA/app" | tail -n +3 | while read -r old; do
      if [[ -n $old && $old != "$VERSION" ]]; then rm -rf "${APP_DATA:?}/app/$old"; fi
    done
  fi
  info "Installation des binaires dans $BIN_DIR"
  put_file "$CLD_SRC" "$BIN_DIR/cld" 755
  # The bundled Qt must not pick up the desktop's Qt plugins or QML modules (another Qt version).
  {
    printf '#!/bin/sh\n'
    printf '# Généré par packaging/install.sh : lance Cadence %s (avec son propre Qt).\n' "$VERSION"
    printf 'unset QT_PLUGIN_PATH QML_IMPORT_PATH QML2_IMPORT_PATH QT_QPA_PLATFORMTHEME QT_STYLE_OVERRIDE QT_QUICK_CONTROLS_STYLE\n'
    printf 'exec %s "$@"\n' "$(sh_quote "$APP_DIR/bin/cld-help")"
  } | put_text "$BIN_DIR/cld-help" 755
else
  info "Installation des binaires dans $BIN_DIR"
  put_file "$CLD_SRC" "$BIN_DIR/cld" 755
  put_file "$APP_SRC" "$BIN_DIR/cld-help" 755
  # A compiled app replaces a prebuilt one: its directory is no longer used.
  if [[ -d $APP_DATA/app ]]; then run rm -rf "$APP_DATA/app"; fi
fi

if ((!MACOS)); then
  info "Installation du lanceur et des icônes"
  sed -e "s|^Exec=cld-help\$|Exec=$(exec_path "$BIN_DIR/cld-help")|" \
    -e "s|^Exec=cld refresh\$|Exec=$(exec_path "$BIN_DIR/cld") refresh|" \
    "$PKG/cld-help.desktop" | put_text "$DATA_HOME/applications/cld-help.desktop" 644
  put_file "$PKG/icons/cld-help.svg" "$DATA_HOME/icons/hicolor/scalable/apps/cld-help.svg" 644
  put_file "$PKG/icons/cld-help-symbolic.svg" "$DATA_HOME/icons/hicolor/symbolic/apps/cld-help-symbolic.svg" 644

  refresh_caches() {
    have update-desktop-database && update-desktop-database "$DATA_HOME/applications" 2>/dev/null || true
    have gtk-update-icon-cache && gtk-update-icon-cache -q -t "$DATA_HOME/icons/hicolor" 2>/dev/null || true
    have kbuildsycoca6 && kbuildsycoca6 >/dev/null 2>&1 || true
  }
  if ((DRY)); then
    printf '    [dry-run] mettre à jour les caches (update-desktop-database, gtk-update-icon-cache, kbuildsycoca6) si présents\n'
  else
    refresh_caches
  fi
fi

# ---------------------------------------------------------------------------------------------
# 4. Répertoires de travail, service, autostart
# ---------------------------------------------------------------------------------------------
info "Création des répertoires de données"
run mkdir -p "$APP_DATA" "$STATE_HOME/cld-help" "$CONFIG_HOME/cld-help"

if ((SERVICE && MACOS)); then
  info "Agent launchd utilisateur (cld daemon)"
  agent_plist="$LAUNCH_AGENTS/$AGENT_LABEL.plist"
  render_plist "$MAC_PKG/$AGENT_LABEL.plist" CLD "$BIN_DIR/cld" STATE_DIR "$STATE_HOME/cld-help" |
    put_text "$agent_plist" 644
  uid=$(id -u)
  # bootout fails when the agent is not loaded yet (first install): that is fine.
  run launchctl bootout "gui/$uid/$AGENT_LABEL" 2>/dev/null || true
  # bootstrap + RunAtLoad starts the daemon, so an already running one restarts on its new binary.
  launchd_bootstrap "$agent_plist"
elif ((SERVICE)); then
  info "Service systemd utilisateur (cld daemon)"
  was_active=0
  if ((!DRY)) && systemctl --user is-active --quiet cld-help.service 2>/dev/null; then was_active=1; fi
  put_file "$PKG/cld-help.service" "$CONFIG_HOME/systemd/user/cld-help.service" 644
  run systemctl --user daemon-reload
  run systemctl --user enable --now cld-help.service
  # enable --now leaves a daemon that is already running on its old binary: restart it.
  if ((was_active)); then
    run systemctl --user restart cld-help.service
  elif ((DRY)); then
    note "(si le service tournait déjà : systemctl --user restart cld-help.service)"
  fi
  # Some systems refuse the unit's sandbox to the user's systemd (no user namespaces, as on
  # Ubuntu 24.04 and later): the daemon then exits with 218/CAPABILITIES or 226/NAMESPACE at
  # once. A drop-in turns off just those options; the seccomp filters stay (local sockets only).
  dropin="$CONFIG_HOME/systemd/user/cld-help.service.d/no-namespaces.conf"
  if ((DRY)); then
    note "(si le système refuse le bac à sable du service : $dropin, puis redémarrage)"
  elif [[ ! -e $dropin ]]; then
    refused=0
    for _ in 1 2 3 4 5 6; do
      sleep 0.5
      case "$(systemctl --user show cld-help.service -p ExecMainStatus --value 2>/dev/null)" in
        218 | 226)
          refused=1
          break
          ;;
      esac
    done
    if ((refused)); then
      warn "ce système refuse le bac à sable du service (espaces de noms utilisateur) : il est allégé"
      put_text "$dropin" 644 <<'EOF'
# Écrit par packaging/install.sh : ce système refuse au systemd de l'utilisateur le bac à sable de
# cld-help.service (pas d'espaces de noms utilisateur, comme Ubuntu 24.04 et suivants). Le démon
# garde ses filtres seccomp : sockets locaux uniquement, pas de nouveaux privilèges.
[Service]
PrivateDevices=no
ProtectKernelLogs=no
ProtectKernelTunables=no
ProtectControlGroups=no
ProtectSystem=no
ProtectHome=no
PrivateTmp=no
ReadWritePaths=
EOF
      systemctl --user daemon-reload
      systemctl --user restart cld-help.service
    fi
  fi
else
  info "Service ignoré (--no-service)"
fi

if ((AUTOSTART && MACOS)); then
  info "Démarrage automatique de l'icône (cld-help --tray)"
  # Only written: launchd loads it at the next login, like the Linux autostart entry.
  render_plist "$MAC_PKG/$TRAY_LABEL.plist" APP_EXEC "$APP_EXEC" |
    put_text "$LAUNCH_AGENTS/$TRAY_LABEL.plist" 644
  note "(pris en compte à la prochaine ouverture de session)"
elif ((AUTOSTART)); then
  info "Démarrage automatique de l'icône (cld-help --tray)"
  sed -e "s|^Exec=cld-help --tray\$|Exec=$(exec_path "$BIN_DIR/cld-help") --tray|" \
    "$PKG/cld-help-autostart.desktop" | put_text "$CONFIG_HOME/autostart/cld-help.desktop" 644
else
  info "Autostart ignoré (--no-autostart)"
fi

# ---------------------------------------------------------------------------------------------
# 4 bis. Mises à jour : install.sh (qui les fait), le désinstalleur, la vérification quotidienne
# ---------------------------------------------------------------------------------------------
info "Programme de mise à jour et désinstalleur ($APP_DATA)"
put_file "$ROOT/install.sh" "$UPDATE_SCRIPT" 755
put_file "$PKG/uninstall.sh" "$APP_DATA/uninstall.sh" 755

SCHEDULE=0
if ((AUTO_UPDATE && SERVICE)) && [[ $CHANNEL != dev ]]; then SCHEDULE=1; fi
if ((SCHEDULE && MACOS)); then
  info "Mises à jour automatiques (agent launchd, une vérification par jour)"
  update_plist="$LAUNCH_AGENTS/$UPDATE_LABEL.plist"
  render_plist "$MAC_PKG/$UPDATE_LABEL.plist" UPDATE "$UPDATE_SCRIPT" STATE_DIR "$STATE_HOME/cld-help" |
    put_text "$update_plist" 644
  uid=$(id -u)
  if ((UPDATING)) && launchctl print "gui/$uid/$UPDATE_LABEL" >/dev/null 2>&1; then
    # This very update may run from that agent: reloading it would stop it halfway.
    note "agent déjà chargé (s'il a changé, pris en compte à la prochaine ouverture de session)"
  else
    run launchctl bootout "gui/$uid/$UPDATE_LABEL" 2>/dev/null || true
    launchd_bootstrap "$update_plist"
  fi
elif ((SCHEDULE)); then
  info "Mises à jour automatiques (minuteur systemd, une vérification par jour)"
  sed -e "s|@UPDATE@|$UPDATE_SCRIPT|" "$PKG/cld-help-update.service" |
    put_text "$CONFIG_HOME/systemd/user/cld-help-update.service" 644
  put_file "$PKG/cld-help-update.timer" "$CONFIG_HOME/systemd/user/cld-help-update.timer" 644
  run systemctl --user daemon-reload
  run systemctl --user enable --now cld-help-update.timer
else
  if [[ $CHANNEL == dev ]]; then
    why="installation depuis cette copie de travail : git pull, puis packaging/install.sh"
  elif ((!SERVICE)); then
    why="--no-service"
  else
    why="--no-auto-update"
  fi
  info "Mises à jour automatiques non programmées ($why)"
  # A previous installation may have scheduled them.
  if ((MACOS)); then
    if [[ -e $LAUNCH_AGENTS/$UPDATE_LABEL.plist ]]; then
      run launchctl bootout "gui/$(id -u)/$UPDATE_LABEL" 2>/dev/null || true
      run rm -f "$LAUNCH_AGENTS/$UPDATE_LABEL.plist"
    fi
  elif [[ -e $CONFIG_HOME/systemd/user/cld-help-update.timer ]]; then
    run systemctl --user disable --now cld-help-update.timer 2>/dev/null || true
    run rm -f "$CONFIG_HOME/systemd/user/cld-help-update.timer" "$CONFIG_HOME/systemd/user/cld-help-update.service"
    run systemctl --user daemon-reload 2>/dev/null || true
  fi
fi

# ---------------------------------------------------------------------------------------------
# 5. Plugin Claude
# ---------------------------------------------------------------------------------------------
if ((PLUGIN)); then
  info "Plugin Claude (marketplace « $MARKETPLACE »)"
  SRC="$ROOT/integration"
  [[ -f "$SRC/.claude-plugin/marketplace.json" ]] || die "marketplace introuvable : $SRC/.claude-plugin/marketplace.json"
  if ((DRY)); then
    printf '    [dry-run] copier %s/{.claude-plugin,claude-plugin} (sans tests/) -> %s\n' "$SRC" "$PLUGIN_DIR"
  else
    stage="$PLUGIN_DIR.new.$$"
    rm -rf "$stage"
    mkdir -p "$stage"
    cp -a "$SRC/.claude-plugin" "$stage/.claude-plugin"
    cp -a "$SRC/claude-plugin" "$stage/claude-plugin"
    rm -rf "$stage/claude-plugin/tests"
    rm -rf "$PLUGIN_DIR.old"
    [[ -e $PLUGIN_DIR ]] && mv "$PLUGIN_DIR" "$PLUGIN_DIR.old"
    mv "$stage" "$PLUGIN_DIR"
    rm -rf "$PLUGIN_DIR.old"
  fi

  plugin_steps() {
    local known=0 installed=0
    if ((!PLUGIN_CLI)); then
      note "claude introuvable dans le PATH de cette mise à jour : fichiers du plugin mis à jour, /reload-plugins dans Claude"
      return 0
    fi
    if ((!DRY)); then
      claude plugin marketplace list 2>/dev/null | grep -q "$MARKETPLACE" && known=1
      claude plugin list 2>/dev/null | grep -q "$PLUGIN_ID" && installed=1
    fi
    if ((known)); then
      claude plugin marketplace update "$MARKETPLACE" || return 1
    else
      run claude plugin marketplace add "$PLUGIN_DIR" || return 1
    fi
    if ((installed)); then
      note "plugin déjà installé (lu depuis $PLUGIN_DIR : /reload-plugins suffit)"
    else
      run claude plugin install "$PLUGIN_ID" --scope user || return 1
    fi
  }
  if ! plugin_steps; then
    warn "l'installation du plugin a échoué ; relancez plus tard :"
    note "claude plugin marketplace add $PLUGIN_DIR && claude plugin install $PLUGIN_ID --scope user"
  fi
else
  info "Plugin ignoré (--no-plugin)"
fi

# ---------------------------------------------------------------------------------------------
# 6. Première mise à jour des données
# ---------------------------------------------------------------------------------------------
info "Import de l'historique et premier calcul"
if ((DRY)) || [[ -x "$BIN_DIR/cld" ]]; then
  run "$BIN_DIR/cld" refresh || warn "premier calcul incomplet (voir « cld doctor »)"
fi

# ---------------------------------------------------------------------------------------------
# 7. Ce qui a été installé, pour install.sh --update et cld doctor
# ---------------------------------------------------------------------------------------------
# Automatic updates turned off with `cld update --disable-auto` stay off across updates.
conf_auto=$SCHEDULE
if ((UPDATING)) && [[ -f $INSTALL_CONF ]]; then
  old_auto=$(sed -n 's/^AUTO_UPDATE=//p' "$INSTALL_CONF" | tail -n 1)
  conf_auto=${old_auto:-$SCHEDULE}
fi
{
  printf '# Écrit par packaging/install.sh : comment Cadence a été installé (lu par update.sh et cld doctor).\n'
  printf 'CHANNEL=%s\nVERSION=%s\n' "$CHANNEL" "$VERSION"
  printf 'PLUGIN=%s\nSERVICE=%s\nAUTOSTART=%s\nAUTO_UPDATE=%s\n' "$PLUGIN" "$SERVICE" "$AUTOSTART" "$conf_auto"
  if ((!PREBUILT)); then printf 'SOURCE_DIR=%s\n' "$ROOT"; fi
  printf 'INSTALLED_AT=%s\n' "$(date +%s)"
} | put_text "$INSTALL_CONF" 644

# ---------------------------------------------------------------------------------------------
echo
if ((DRY)); then
  info "Simulation terminée : aucune modification n'a été faite."
else
  info "Cadence $VERSION est installé."
  if ((MACOS)); then
    note "Ouvrir l'application : open ~/Applications/Cadence.app (ou cld-help)"
    note "État : cld status    Diagnostic : cld doctor"
    if ((SERVICE)); then note "Service : launchctl print gui/$(id -u)/$AGENT_LABEL"; fi
  else
    note "Ouvrir l'application : cld-help    État : cld status    Diagnostic : cld doctor"
  fi
  ((PLUGIN)) && note "Dans Claude : /reload-plugins (ou relancer les sessions) puis /quota"
  ((SCHEDULE)) && note "Mises à jour : automatiques, une fois par jour (cld update --check pour vérifier)"
  case ":$PATH:" in
    *":$BIN_DIR:"*) ;;
    *) warn "$BIN_DIR n'est pas dans le PATH de ce terminal." ;;
  esac
fi
