#!/usr/bin/env bash
# Retire l'ancien outil « forecast » (script claude-forecast + mod du marketplace local-mods).
# Suit le manifeste de suppression de docs/research/01-old-forecast.md, section 7.
#
#   packaging/remove-old-forecast.sh            simulation : liste ce qui serait fait (par défaut)
#   packaging/remove-old-forecast.sh --apply    archive puis supprime
#
# Avec --apply :
#   1. archive tout ce qui va être touché dans
#      ~/.local/share/cld-help/archive/old-forecast-<date>.tar.gz (lecture réservée à l'utilisateur) ;
#   2. utilise les commandes officielles (claude plugin uninstall forecast@local-mods, puis
#      claude plugin marketplace remove local-mods, seulement si forecast en est le seul plugin) ;
#   3. nettoie ce que ces commandes laissent (entrées JSON de Claude Code, deux tables de la
#      configuration de Codex), avec une copie « .bak-forecast-<date> » à côté de chaque fichier édité ;
#   4. supprime les fichiers et dossiers listés (jamais __pycache__/ lui-même, ni
#      plan-usage-history.json, ni les transcriptions).
# Rien d'autre n'est touché. Le fichier ~/.claude.json (compteurs pluginUsage) et la position
# d'icône de Plasma sont volontairement laissés : cosmétiques, et réécrits en continu.
set -euo pipefail

APPLY=0
for arg in "$@"; do
  case "$arg" in
    --apply) APPLY=1 ;;
    --dry-run) APPLY=0 ;;
    -h | --help)
      sed -n '2,19p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "Option inconnue : $arg (voir --help)" >&2
      exit 2
      ;;
  esac
done

DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
STAMP=$(date +%Y-%m-%d)
ARCHIVE_DIR="$DATA_HOME/cld-help/archive"
ARCHIVE="$ARCHIVE_DIR/old-forecast-$STAMP.tar.gz"

CLAUDE_DIR="$HOME/.claude"
CODEX_DIR="$HOME/.codex"
PLUGIN_KEY="forecast@local-mods"
MARKET_KEY="local-mods"

# Exactly the manifest (research report 01, section 7.3).
FILES=(
  "$HOME/.local/bin/claude-forecast"
  "$HOME/.local/bin/__pycache__/claude-forecastcpython-314.pyc"
)
DIRS=(
  "$CLAUDE_DIR/local-mods"
  "$CLAUDE_DIR/dev-mods/685479d0-a56e-48f9-8e40-0162c0aef08c"
  "$CLAUDE_DIR/plugins/cache/local-mods"
  "$CODEX_DIR/plugins/cache/local-mods"
)
SETTINGS="$CLAUDE_DIR/settings.json"
INSTALLED="$CLAUDE_DIR/plugins/installed_plugins.json"
KNOWN="$CLAUDE_DIR/plugins/known_marketplaces.json"
CODEX_CONFIG="$CODEX_DIR/config.toml"
LOCAL_MODS_MARKET="$CLAUDE_DIR/local-mods/.claude-plugin/marketplace.json"

info() { printf '\033[1m==>\033[0m %s\n' "$*"; }
note() { printf '    %s\n' "$*"; }
warn() { printf '\033[33mAttention :\033[0m %s\n' "$*" >&2; }
die() {
  printf '\033[31mErreur :\033[0m %s\n' "$*" >&2
  exit 1
}
have() { command -v "$1" >/dev/null 2>&1; }

have jq || die "jq est requis."
have python3 || die "python3 est requis (contrôle du TOML de Codex)."

# ---------------------------------------------------------------------------------------------
# Read-only inspection: what is there, what would be edited.
# ---------------------------------------------------------------------------------------------
json_has() { # FILE JQ-BOOLEAN-EXPR
  [[ -f $1 ]] && jq -e "$2" "$1" >/dev/null 2>&1
}

# Does the local marketplace hold anything besides forecast? Then it must stay registered.
keep_market=0
if [[ -f $LOCAL_MODS_MARKET ]]; then
  jq -e '[.plugins[]? | select(.name != "forecast")] | length > 0' "$LOCAL_MODS_MARKET" >/dev/null 2>&1 && keep_market=1
fi

need_settings=0 need_installed=0 need_known=0 need_codex=0
if ((keep_market)); then
  json_has "$SETTINGS" ".enabledPlugins // {} | has(\"$PLUGIN_KEY\")" && need_settings=1
else
  json_has "$SETTINGS" "(.enabledPlugins // {} | has(\"$PLUGIN_KEY\")) or (.extraKnownMarketplaces // {} | has(\"$MARKET_KEY\"))" && need_settings=1
fi
json_has "$INSTALLED" ".plugins // {} | has(\"$PLUGIN_KEY\")" && need_installed=1
((keep_market)) || { json_has "$KNOWN" "has(\"$MARKET_KEY\")" && need_known=1; }
if ((keep_market)); then
  codex_re='^\[plugins\."forecast@local-mods"\][[:space:]]*(#.*)?$'
else
  codex_re='^\[(marketplaces\.local-mods|plugins\."forecast@local-mods")\][[:space:]]*(#.*)?$'
fi
codex_tables() { grep -n -E "$codex_re" "$CODEX_CONFIG" 2>/dev/null || true; }
[[ -f $CODEX_CONFIG && -n $(codex_tables) ]] && need_codex=1

existing=()
for p in "${FILES[@]}" "${DIRS[@]}"; do
  [[ -e $p || -L $p ]] && existing+=("$p")
done
edited=()
((need_settings)) && edited+=("$SETTINGS")
((need_installed)) && edited+=("$INSTALLED")
((need_known)) && edited+=("$KNOWN")
((need_codex)) && edited+=("$CODEX_CONFIG")

# ---------------------------------------------------------------------------------------------
# Plan
# ---------------------------------------------------------------------------------------------
if ((APPLY)); then info "Suppression de l'ancien outil forecast (--apply)"; else info "Simulation (rien n'est modifié ; --apply pour agir)"; fi

pgrep -x claude >/dev/null 2>&1 && warn "des sessions Claude tournent : fermez celles qui utilisent le mod pour qu'il disparaisse, le reste est sans risque."
pgrep -i codex >/dev/null 2>&1 && warn "Codex semble ouvert : il peut ré-importer le marketplace local-mods au prochain lancement."

echo
info "1. Archive"
note "destination : $ARCHIVE"
if ((${#existing[@]} + ${#edited[@]} == 0)); then
  note "rien à archiver (l'ancien outil n'est plus là)"
else
  for p in "${existing[@]}" "${edited[@]}"; do note "contient : $p"; done
fi

echo
info "2. Commandes officielles"
if ((need_installed)); then
  note "claude plugin uninstall $PLUGIN_KEY --scope user"
else
  note "forecast n'est pas installé selon installed_plugins.json : désinstallation ignorée"
fi
if ((keep_market)); then
  note "marketplace $MARKET_KEY : contient d'autres plugins, conservé (seul forecast est retiré)"
elif ((need_known)); then
  note "claude plugin marketplace remove $MARKET_KEY"
else
  note "marketplace $MARKET_KEY non déclaré : retrait ignoré"
fi

echo
info "3. Entrées à nettoyer si les commandes les laissent"
((need_settings)) && note "$SETTINGS : .enabledPlugins[\"$PLUGIN_KEY\"], .extraKnownMarketplaces[\"$MARKET_KEY\"]" || note "settings.json : propre"
((need_installed)) && note "$INSTALLED : .plugins[\"$PLUGIN_KEY\"]" || note "installed_plugins.json : propre"
((need_known)) && note "$KNOWN : \"$MARKET_KEY\"" || note "known_marketplaces.json : propre"
((need_codex)) && note "$CODEX_CONFIG : tables [marketplaces.local-mods] et [plugins.\"$PLUGIN_KEY\"]" || note "Codex config.toml : propre"

echo
info "4. Fichiers et dossiers supprimés"
for p in "${FILES[@]}" "${DIRS[@]}"; do
  if [[ -e $p || -L $p ]]; then note "supprimer : $p"; else note "absent    : $p"; fi
done
note "conservés : ~/.local/bin/__pycache__/ (et ses autres fichiers), ~/.config/Claude/plan-usage-history.json, les transcriptions"

if ((!APPLY)); then
  echo
  info "Simulation terminée : aucune modification n'a été faite."
  exit 0
fi

# ---------------------------------------------------------------------------------------------
# Apply
# ---------------------------------------------------------------------------------------------
echo
info "Application"
umask 077

# 1. Archive first; abort if it cannot be verified.
if ((${#existing[@]} + ${#edited[@]} > 0)); then
  mkdir -p "$ARCHIVE_DIR"
  rel=()
  for p in "${existing[@]}" "${edited[@]}"; do rel+=("${p#/}"); done
  tar -C / -czf "$ARCHIVE.part" "${rel[@]}"
  count=$(tar -tzf "$ARCHIVE.part" | wc -l)
  ((count > 0)) || die "archive vide, abandon."
  mv -f "$ARCHIVE.part" "$ARCHIVE"
  chmod 600 "$ARCHIVE"
  note "archive : $ARCHIVE ($count entrées)"
fi

# 2. Official commands.
if ((need_installed)); then
  if have claude; then
    claude plugin uninstall "$PLUGIN_KEY" --scope user || warn "claude plugin uninstall a échoué ; nettoyage manuel ci-dessous"
  else
    warn "claude introuvable ; nettoyage manuel ci-dessous"
  fi
fi
if ((need_known)) && have claude; then
  claude plugin marketplace remove "$MARKET_KEY" || warn "claude plugin marketplace remove a échoué ; nettoyage manuel ci-dessous"
fi

# 3. Leftovers. Each edit re-reads the file now (the commands above may have changed it), keeps a
# backup and replaces the file atomically with the same mode.
edit_json() { # FILE JQ-FILTER
  local f=$1 filter=$2 tmp
  [[ -f $f ]] || return 0
  local before after
  before=$(jq -S . "$f")
  after=$(jq -S "$filter" "$f")
  [[ $before == "$after" ]] && return 0
  cp -p "$f" "$f.bak-forecast-$STAMP"
  tmp="$f.tmp.$$"
  cp -p "$f" "$tmp"
  jq "$filter" "$f" >"$tmp"
  jq -e . "$tmp" >/dev/null
  mv -f "$tmp" "$f"
  note "édité : $f (copie : $f.bak-forecast-$STAMP)"
}
if ((keep_market)); then
  edit_json "$SETTINGS" "del(.enabledPlugins[\"$PLUGIN_KEY\"])"
else
  edit_json "$SETTINGS" "del(.enabledPlugins[\"$PLUGIN_KEY\"], .extraKnownMarketplaces[\"$MARKET_KEY\"])"
  edit_json "$KNOWN" "del(.[\"$MARKET_KEY\"])"
fi
edit_json "$INSTALLED" "del(.plugins[\"$PLUGIN_KEY\"])"

if [[ -f $CODEX_CONFIG && -n $(codex_tables) ]]; then
  tmp="$CODEX_CONFIG.tmp.$$"
  cp -p "$CODEX_CONFIG" "$tmp"
  awk -v keep_market="$keep_market" '
    function target(l) { return (!keep_market && l ~ /^\[marketplaces\.local-mods\][ \t]*(#.*)?$/) || l ~ /^\[plugins\."forecast@local-mods"\][ \t]*(#.*)?$/ }
    /^\[/ {
      if (target($0)) { skipping = 1; held = ""; dropped = 1; next }
      skipping = 0
      if (dropped) { print ""; dropped = 0 }
    }
    skipping { next }
    /^[ \t]*$/ { held = held $0 "\n"; next }
    { printf "%s", held; held = ""; print }
    END { printf "%s", held }
  ' "$CODEX_CONFIG" >"$tmp"
  # The result must still be valid TOML and must have lost exactly the two tables.
  python3 -I - "$tmp" "$keep_market" <<'PY' || { rm -f "$tmp"; die "le TOML de Codex serait invalide après édition : fichier laissé tel quel."; }
import sys, tomllib
with open(sys.argv[1], "rb") as f:
    data = tomllib.load(f)
assert sys.argv[2] == "1" or "local-mods" not in data.get("marketplaces", {}), "table still present"
assert "forecast@local-mods" not in data.get("plugins", {}), "table still present"
PY
  cp -p "$CODEX_CONFIG" "$CODEX_CONFIG.bak-forecast-$STAMP"
  mv -f "$tmp" "$CODEX_CONFIG"
  note "édité : $CODEX_CONFIG (copie : $CODEX_CONFIG.bak-forecast-$STAMP)"
fi

# 4. Files and directories of the manifest (exact paths only).
for p in "${FILES[@]}"; do
  if [[ -e $p || -L $p ]]; then
    rm -f -- "$p"
    note "supprimé : $p"
  fi
done
for p in "${DIRS[@]}"; do
  [[ -e $p || -L $p ]] || continue
  case "$p" in
    "$CLAUDE_DIR/local-mods" | "$CLAUDE_DIR/plugins/cache/local-mods" | "$CODEX_DIR/plugins/cache/local-mods")
      if ((keep_market)); then
        # Other plugins live in this marketplace: only forecast/ goes.
        if [[ -e $p/forecast ]]; then
          rm -rf -- "$p/forecast"
          note "supprimé : $p/forecast (marketplace conservé)"
        fi
        if [[ $p == "$CLAUDE_DIR/local-mods" && -f $LOCAL_MODS_MARKET ]]; then
          cp -p "$LOCAL_MODS_MARKET" "$LOCAL_MODS_MARKET.bak-forecast-$STAMP"
          tmp="$LOCAL_MODS_MARKET.tmp.$$"
          cp -p "$LOCAL_MODS_MARKET" "$tmp"
          jq '.plugins |= map(select(.name != "forecast"))' "$LOCAL_MODS_MARKET" >"$tmp" && mv -f "$tmp" "$LOCAL_MODS_MARKET"
        fi
        continue
      fi
      ;;
  esac
  rm -rf -- "$p"
  note "supprimé : $p"
done

# ---------------------------------------------------------------------------------------------
# Check (report 01, section 7.5)
# ---------------------------------------------------------------------------------------------
echo
info "Contrôle"
if resolved=$(command -v claude-forecast 2>/dev/null); then warn "claude-forecast est encore dans le PATH : $resolved (hors manifeste, non supprimé)"; else note "claude-forecast : absent du PATH"; fi
left=$(grep -n -i 'forecast\|local-mods' "$SETTINGS" "$INSTALLED" "$KNOWN" "$CODEX_CONFIG" 2>/dev/null || true)
if [[ -n $left ]]; then
  warn "références restantes (à examiner à la main) :"
  printf '%s\n' "$left" | sed 's/^/    /' | cut -c1-200
else
  note "aucune référence restante dans settings.json, installed_plugins.json, known_marketplaces.json, config.toml"
fi
for p in "${DIRS[@]}"; do [[ -e $p ]] && ((!keep_market)) && warn "toujours présent : $p"; done
[[ -d "$HOME/.local/bin/__pycache__" ]] && note "__pycache__/ conservé"
echo
info "Terminé. Redémarrez les sessions Claude ouvertes (ou /reload-plugins) pour retirer le bouton « Prévision »."
