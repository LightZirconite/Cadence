#!/usr/bin/env bash
# Installation de Cadence (cld-help) pour l'utilisateur courant. Idempotent, jamais de sudo.
#
#   packaging/install.sh [--dry-run] [--skip-build] [--no-plugin] [--no-service] [--no-autostart]
#
# Linux, tout sous ~/.local et ~/.config :
#   binaires        ~/.local/bin/cld  ~/.local/bin/cld-help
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
#
# CLD_HELP_OS=Darwin force la branche macOS (pour la tester avec --dry-run sous Linux).
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
PKG="$ROOT/packaging"

DRY=0 BUILD=1 PLUGIN=1 SERVICE=1 AUTOSTART=1
for arg in "$@"; do
  case "$arg" in
    --dry-run) DRY=1 ;;
    --skip-build) BUILD=0 ;;
    --no-plugin) PLUGIN=0 ;;
    --no-service) SERVICE=0 ;;
    --no-autostart) AUTOSTART=0 ;;
    -h | --help)
      sed -n '2,20p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "Option inconnue : $arg (voir --help)" >&2
      exit 2
      ;;
  esac
done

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

# ---------------------------------------------------------------------------------------------
[[ -f "$ROOT/Cargo.toml" && -f "$PKG/cld-help.service" ]] || die "racine du projet introuvable ($ROOT)."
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
((PLUGIN)) && { have claude || missing+=("claude (ou utiliser --no-plugin)"); }
if ((MACOS)); then
  ((SERVICE)) && { have launchctl || missing+=("launchctl (ou utiliser --no-service)"); }
else
  ((SERVICE)) && { have systemctl || missing+=("systemctl (ou utiliser --no-service)"); }
fi
if ((${#missing[@]})); then
  if ((MACOS)); then
    note "Sur macOS : brew install qtbase qtdeclarative cmake ninja ; Rust (cargo) via https://rustup.rs"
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
if ((BUILD)); then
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
if ((MACOS)); then
  APP_SRC=$(find_bundle || true)
  if ((DRY)) && [[ -z $APP_SRC ]]; then APP_SRC="$APP_BUILD_DIR/cld-help.app"; fi
else
  APP_SRC=$(find_app || true)
  if ((DRY)) && [[ -z $APP_SRC ]]; then APP_SRC="$APP_BUILD_DIR/cld-help"; fi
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
  put_bundle "$APP_SRC" "$APP_BUNDLE"

  info "Installation des binaires dans $BIN_DIR"
  put_file "$CLD_SRC" "$BIN_DIR/cld" 755
  # A wrapper rather than a symlink, so the executable always runs from inside its bundle.
  {
    printf '#!/bin/sh\n'
    printf '# Généré par packaging/install.sh : lance Cadence.app.\n'
    printf 'exec %s "$@"\n' "$(sh_quote "$APP_EXEC")"
  } | put_text "$BIN_DIR/cld-help" 755
else
  info "Installation des binaires dans $BIN_DIR"
  put_file "$CLD_SRC" "$BIN_DIR/cld" 755
  put_file "$APP_SRC" "$BIN_DIR/cld-help" 755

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
  # Right after a bootout, bootstrap can fail with "Input/output error" for a moment: retry.
  if ((DRY)); then
    printf '    [dry-run] launchctl bootstrap gui/%s %s (jusqu'\''à 5 essais)\n' "$uid" "$agent_plist"
  else
    try=1
    until launchctl bootstrap "gui/$uid" "$agent_plist" 2>/dev/null; do
      if ((try >= 4)); then
        # Last try: let launchctl's own error message through.
        launchctl bootstrap "gui/$uid" "$agent_plist" || die "launchctl bootstrap a échoué pour $agent_plist"
        break
      fi
      try=$((try + 1))
      sleep 1
    done
  fi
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
echo
if ((DRY)); then
  info "Simulation terminée : aucune modification n'a été faite."
else
  info "Cadence est installé."
  if ((MACOS)); then
    note "Ouvrir l'application : open ~/Applications/Cadence.app (ou cld-help)"
    note "État : cld status    Diagnostic : cld doctor"
    if ((SERVICE)); then note "Service : launchctl print gui/$(id -u)/$AGENT_LABEL"; fi
  else
    note "Ouvrir l'application : cld-help    État : cld status    Diagnostic : cld doctor"
  fi
  ((PLUGIN)) && note "Dans Claude : /reload-plugins (ou relancer les sessions) puis /quota"
  case ":$PATH:" in
    *":$BIN_DIR:"*) ;;
    *) warn "$BIN_DIR n'est pas dans le PATH de ce terminal." ;;
  esac
fi
