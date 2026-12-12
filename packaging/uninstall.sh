#!/usr/bin/env bash
# Désinstallation de Cadence (cld-help) : l'inverse de install.sh.
#
#   packaging/uninstall.sh [--dry-run] [--purge] [--yes] [--no-plugin]
#   ~/.local/share/cld-help/uninstall.sh …   (la copie que l'installation laisse, mêmes options)
#
# Par défaut la base de données, la configuration et l'état sont conservés.
#   --purge       supprime aussi la base (~/.local/share/cld-help), l'état et la configuration.
#                 Les archives de l'ancien outil (archive/) sont toujours conservées.
#   --yes         ne demande pas de confirmation pour --purge
#   --no-plugin   ne touche pas au plugin Claude
#
# Retire aussi la vérification quotidienne des mises à jour, l'application précompilée
# (~/.local/share/cld-help/app), le clone des sources (src, build) et install.conf.
# Sur macOS, retire aussi les agents launchd (~/Library/LaunchAgents/io.github.lightzirconite.*)
# et ~/Applications/Cadence.app. CLD_HELP_OS=Darwin force cette branche (essai avec --dry-run).
set -euo pipefail

DRY=0 PURGE=0 YES=0 PLUGIN=1
for arg in "$@"; do
  case "$arg" in
    --dry-run) DRY=1 ;;
    --purge) PURGE=1 ;;
    --yes) YES=1 ;;
    --no-plugin) PLUGIN=0 ;;
    -h | --help)
      awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 { exit }' "${BASH_SOURCE[0]}"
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

# Darwin = macOS ; tout le reste suit le chemin Linux. CLD_HELP_OS sert de point d'essai : avec
# CLD_HELP_OS=Darwin et --dry-run, la branche macOS se simule sous Linux.
OS=${CLD_HELP_OS:-$(uname -s)}
MACOS=0
[[ $OS == Darwin ]] && MACOS=1
APP_BUNDLE="$HOME/Applications/Cadence.app"
LAUNCH_AGENTS="$HOME/Library/LaunchAgents"
AGENT_LABEL="io.github.lightzirconite.cld-help"
TRAY_LABEL="$AGENT_LABEL.tray"
UPDATE_LABEL="$AGENT_LABEL.update"

info() { printf '\033[1m==>\033[0m %s\n' "$*"; }
note() { printf '    %s\n' "$*"; }
warn() { printf '\033[33mAttention :\033[0m %s\n' "$*" >&2; }

run() {
  if ((DRY)); then
    printf '    [dry-run] %s\n' "$*"
  else
    "$@"
  fi
}

# remove PATH...: rm -rf of exactly these paths (only what exists is reported).
remove() {
  local p
  for p in "$@"; do
    if [[ -e $p || -L $p ]]; then
      run rm -rf -- "$p"
    else
      note "absent : $p"
    fi
  done
}

have() { command -v "$1" >/dev/null 2>&1; }

((DRY)) && info "Mode simulation (--dry-run) : rien n'est modifié."

if ((PURGE && !DRY && !YES)); then
  echo "--purge supprimera la base de données, l'état et la configuration de Cadence :"
  note "$APP_DATA (sauf archive/)"
  note "$STATE_HOME/cld-help"
  note "$CONFIG_HOME/cld-help"
  read -r -p "Confirmer ? [o/N] " answer
  [[ $answer == o || $answer == O || $answer == y || $answer == Y ]] || {
    echo "Abandon."
    exit 1
  }
fi

if ((MACOS)); then
  # 1. Agents launchd (service et icône), puis l'application
  info "Agents launchd utilisateur (service et démarrage automatique)"
  if ((DRY)) || have launchctl; then
    uid=$(id -u)
    # bootout stops the job; it fails when the agent is not loaded, which is fine. Only agents
    # installed under this HOME: launchctl talks to the session whatever HOME says.
    for label in "$AGENT_LABEL" "$TRAY_LABEL" "$UPDATE_LABEL"; do
      [[ -e $LAUNCH_AGENTS/$label.plist ]] || continue
      run launchctl bootout "gui/$uid/$label" 2>/dev/null || note "agent $label non chargé"
    done
  else
    note "launchctl absent"
  fi
  remove "$LAUNCH_AGENTS/$AGENT_LABEL.plist" "$LAUNCH_AGENTS/$TRAY_LABEL.plist" "$LAUNCH_AGENTS/$UPDATE_LABEL.plist"

  # 2. Application
  info "Application"
  remove "$APP_BUNDLE"
else
  # 1. Service
  info "Service systemd utilisateur"
  # Only units installed under this configuration directory: systemctl talks to the session's
  # systemd whatever HOME says, so an installation elsewhere (or --no-service) leaves it alone.
  UNITS="$CONFIG_HOME/systemd/user"
  had_units=0
  if [[ -e $UNITS/cld-help.service || -e $UNITS/cld-help-update.timer ]]; then had_units=1; fi
  if ((had_units)) && have systemctl; then
    if [[ -e $UNITS/cld-help.service ]]; then
      run systemctl --user disable --now cld-help.service || note "service non actif"
    fi
    if [[ -e $UNITS/cld-help-update.timer ]]; then
      run systemctl --user disable --now cld-help-update.timer || note "minuteur des mises à jour non actif"
    fi
  elif ((had_units)); then
    note "systemctl absent"
  fi
  remove "$UNITS/cld-help.service" "$UNITS/cld-help.service.d" "$UNITS/cld-help-update.timer" "$UNITS/cld-help-update.service"
  if ((had_units)) && have systemctl; then run systemctl --user daemon-reload || true; fi

  # 2. Autostart, lanceur, icônes
  info "Démarrage automatique, lanceur et icônes"
  remove "$CONFIG_HOME/autostart/cld-help.desktop" \
    "$DATA_HOME/applications/cld-help.desktop" \
    "$DATA_HOME/icons/hicolor/scalable/apps/cld-help.svg" \
    "$DATA_HOME/icons/hicolor/symbolic/apps/cld-help-symbolic.svg"
  if ((!DRY)); then
    have update-desktop-database && update-desktop-database "$DATA_HOME/applications" 2>/dev/null || true
    have gtk-update-icon-cache && gtk-update-icon-cache -q -t "$DATA_HOME/icons/hicolor" 2>/dev/null || true
    have kbuildsycoca6 && kbuildsycoca6 >/dev/null 2>&1 || true
  fi
fi

# 3. Plugin Claude (avant de supprimer son dossier)
if ((PLUGIN)); then
  info "Plugin Claude"
  if have claude; then
    # No pre-check: both commands simply fail when there is nothing to remove.
    run claude plugin uninstall "$PLUGIN_ID" --scope user || note "plugin non installé"
    run claude plugin marketplace remove "$MARKETPLACE" || note "marketplace « $MARKETPLACE » non déclaré"
  else
    warn "claude introuvable : retirez le plugin à la main (claude plugin uninstall $PLUGIN_ID)"
  fi
  remove "$PLUGIN_DIR"
else
  info "Plugin ignoré (--no-plugin)"
fi

# 4. Binaires, application précompilée, sources, programme de mise à jour
info "Binaires et programmes"
remove "$BIN_DIR/cld" "$BIN_DIR/cld-help" "$APP_DATA/app" "$APP_DATA/src" "$APP_DATA/build" \
  "$APP_DATA/update.sh" "$APP_DATA/uninstall.sh" "$CONFIG_HOME/cld-help/install.conf"

# 5. Données
if ((PURGE)); then
  info "Purge des données (les archives restent)"
  if [[ -d $APP_DATA ]]; then
    shopt -s dotglob nullglob
    for p in "$APP_DATA"/*; do
      [[ $p == "$APP_DATA/archive" ]] && continue
      remove "$p"
    done
    shopt -u dotglob nullglob
    ((DRY)) || rmdir "$APP_DATA" 2>/dev/null || true
  else
    note "absent : $APP_DATA"
  fi
  remove "$STATE_HOME/cld-help" "$CONFIG_HOME/cld-help"
else
  info "Données conservées (base, état, configuration) ; --purge pour les supprimer"
  note "$APP_DATA/cld.db"
fi

echo
if ((DRY)); then
  info "Simulation terminée : aucune modification n'a été faite."
else
  info "Cadence est désinstallé."
fi
