#!/usr/bin/env bash
# Cadence installer and updater: installs the latest release for the current user, never with sudo.
#
#   curl -fsSL https://raw.githubusercontent.com/LightZirconite/Cadence/main/install.sh | bash
#
# Run with --help for the options. Installed as ~/.local/share/cld-help/update.sh, the same script
# does the updates (`cld update`, and the daily check of the systemd timer or launchd agent).
# Runs under macOS's /bin/bash 3.2: no associative arrays, no empty array expansions.
set -euo pipefail

usage() {
  cat <<'EOF'
Cadence installer and updater. Installs the latest release for the current user, never with sudo.

  curl -fsSL https://raw.githubusercontent.com/LightZirconite/Cadence/main/install.sh | bash
  curl -fsSL https://raw.githubusercontent.com/LightZirconite/Cadence/main/install.sh | bash -s -- --no-plugin

Linux x86_64 and macOS get the prebuilt release from GitHub. Other systems, or --from-source,
build a clone of the repository (needs git, Rust, CMake, Ninja and Qt 6.8 or later).

Install options:
  --version X.Y.Z         install this release instead of the latest one
  --from-source           build from source instead of downloading the prebuilt release
  --no-plugin             skip the Claude Code plugin
  --no-service            skip the background collector and the automatic updates
  --no-autostart          do not start the tray icon at login
  --no-auto-update        skip the daily update check
  --dry-run               show what would be done, change nothing

Update options (`cld update` and the daily check run the installed copy,
~/.local/share/cld-help/update.sh):
  --update                install the latest release if it is newer than the installed one
  --check                 only compare the installed and the latest version
  --auto                  with --update: quiet, and skipped when automatic updates are off or
                          the last check is less than 12 hours old
  --enable-auto-update    turn the daily update on again
  --disable-auto-update   turn it off (`cld update` keeps working)

Releases are signed with minisign. Updates check the signature with the installed cld; a first
install checks it when minisign is installed (otherwise HTTPS and SHA256SUMS only).

CADENCE_REPO (owner/name), CADENCE_API_URL and CADENCE_DOWNLOAD_URL point it at another
repository or at a local copy of the releases (file:// URLs work), for forks and tests;
CADENCE_MINISIGN_PUBKEY replaces the signing key.
EOF
}

REPO=${CADENCE_REPO:-LightZirconite/Cadence}
API_URL=${CADENCE_API_URL:-https://api.github.com/repos/$REPO}
DOWNLOAD_URL=${CADENCE_DOWNLOAD_URL:-https://github.com/$REPO/releases/download}
GIT_URL=${CADENCE_GIT_URL:-https://github.com/$REPO.git}
# The minisign key the releases are signed with (also built into cld, and in INSTALL.md).
# CADENCE_MINISIGN_PUBKEY replaces it, for forks and tests.
PUBKEY=${CADENCE_MINISIGN_PUBKEY:-RWTb/wYg7YdntEmGjzpfLk0ofpj3nDlQFGYFVI/5xqCuXT+MsTj0PvzO}

DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
CONFIG_HOME="${XDG_CONFIG_HOME:-$HOME/.config}"
STATE_HOME="${XDG_STATE_HOME:-$HOME/.local/state}"
APP_DATA="$DATA_HOME/cld-help"
CONF="$CONFIG_HOME/cld-help/install.conf"
STATE_DIR="${CLD_HELP_STATE_DIR:-$STATE_HOME/cld-help}"
STATE="$STATE_DIR/update.state"
CHECK_EVERY=$((12 * 3600))

# Scheduled runs (systemd, launchd) get a short PATH: add where cld and claude usually live.
PATH="$HOME/.local/bin:$PATH:/opt/homebrew/bin:/usr/local/bin"
export PATH

MODE=install WANT="" FROM_SOURCE=0 DRY=0 AUTO=0 UPDATING=0
PLUGIN=1 SERVICE=1 AUTOSTART=1 AUTO_UPDATE=1
# SCHEDULE: install the daily check. AUTO_UPDATE (install.conf) can turn it off later without
# removing it: `cld update --disable-auto`.
SCHEDULE=1
WORK="" LOCK=""

if [[ -t 1 ]]; then BOLD=$'\033[1m' RED=$'\033[31m' YELLOW=$'\033[33m' RESET=$'\033[0m'; else BOLD="" RED="" YELLOW="" RESET=""; fi
info() { printf '%s==>%s %s\n' "$BOLD" "$RESET" "$*"; }
note() { printf '    %s\n' "$*"; }
warn() { printf '%sWarning:%s %s\n' "$YELLOW" "$RESET" "$*" >&2; }
die() {
  printf '%sError:%s %s\n' "$RED" "$RESET" "$*" >&2
  exit 1
}
have() { command -v "$1" >/dev/null 2>&1; }
now() { date +%s; }

while (($#)); do
  case "$1" in
    --version)
      [[ $# -ge 2 ]] || die "--version needs a version number"
      WANT=${2#v}
      shift
      ;;
    --version=*) WANT=${1#*=} WANT=${WANT#v} ;;
    --from-source) FROM_SOURCE=1 ;;
    --no-plugin) PLUGIN=0 ;;
    --no-service) SERVICE=0 ;;
    --no-autostart) AUTOSTART=0 ;;
    --no-auto-update) AUTO_UPDATE=0 ;;
    --dry-run) DRY=1 ;;
    --update) MODE=update ;;
    --check) MODE=check ;;
    --auto) AUTO=1 ;;
    --enable-auto-update) MODE=enable ;;
    --disable-auto-update) MODE=disable ;;
    -h | --help)
      usage
      exit 0
      ;;
    *) die "unknown option: $1 (see --help)" ;;
  esac
  shift
done

cleanup() {
  if [[ -n $WORK ]]; then rm -rf "$WORK"; fi
  if [[ -n $LOCK ]]; then rmdir "$LOCK" 2>/dev/null || true; fi
  return 0
}
trap cleanup EXIT

# ---------------------------------------------------------------------------------------------
# install.conf (written by packaging/install.sh) and update.state (written here): KEY=value lines.
# ---------------------------------------------------------------------------------------------
kv_get() { # FILE KEY DEFAULT
  local v=""
  if [[ -f $1 ]]; then v=$(sed -n "s/^$2=//p" "$1" | tail -n 1); fi
  printf '%s' "${v:-$3}"
}

kv_set() { # FILE KEY=VALUE...
  local file=$1 tmp keys="" kv
  shift
  mkdir -p "$(dirname "$file")"
  tmp="$file.new.$$"
  for kv in "$@"; do keys="$keys|${kv%%=*}"; done
  {
    if [[ -f $file ]]; then grep -Ev "^(${keys#|})=" "$file" || true; fi
    printf '%s\n' "$@"
  } >"$tmp"
  mv -f "$tmp" "$file"
}

conf_get() { kv_get "$CONF" "$1" "$2"; }
state_get() { kv_get "$STATE" "$1" "$2"; }
state_set() {
  if ((DRY)); then return 0; fi
  kv_set "$STATE" "$@"
}

# One line, no newline, short enough for doctor.
oneline() { printf '%s' "$*" | tr '\n\r' '  ' | cut -c1-200; }

# ---------------------------------------------------------------------------------------------
# Releases
# ---------------------------------------------------------------------------------------------
fetch() { # URL [OUT]
  if [[ $# -ge 2 ]]; then
    curl -fsSL --retry 3 --connect-timeout 15 -o "$2" "$1"
  else
    curl -fsSL --retry 3 --connect-timeout 15 "$1"
  fi
}

latest_version() {
  local json tag="" url
  if json=$(fetch "$API_URL/releases/latest" 2>/dev/null); then
    tag=$(printf '%s\n' "$json" | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' | head -n 1)
  fi
  if [[ -z $tag && -z ${CADENCE_API_URL:-} ]]; then
    # The API allows 60 requests an hour per address; the release page redirect has no such limit.
    url=$(curl -fsSL --retry 3 --connect-timeout 15 -o /dev/null -w '%{url_effective}' \
      "https://github.com/$REPO/releases/latest" 2>/dev/null || true)
    case "$url" in */releases/tag/*) tag=${url##*/releases/tag/} ;; esac
  fi
  [[ -n $tag ]] || return 1
  printf '%s' "${tag#v}"
}

# version_gt A B: A is a later version than B (numeric X.Y.Z; a suffix such as -rc1 is ignored).
version_gt() {
  local a=$1 b=$2 x y
  while [[ -n $a || -n $b ]]; do
    x=${a%%.*} y=${b%%.*}
    if [[ $a == *.* ]]; then a=${a#*.}; else a=""; fi
    if [[ $b == *.* ]]; then b=${b#*.}; else b=""; fi
    x=${x%%[!0-9]*} y=${y%%[!0-9]*}
    x=$((10#${x:-0})) y=$((10#${y:-0}))
    if ((x > y)); then return 0; fi
    if ((x < y)); then return 1; fi
  done
  return 1
}

sha256() {
  if have sha256sum; then
    sha256sum "$1" | awk '{print $1}'
  else
    shasum -a 256 "$1" | awk '{print $1}'
  fi
}

# The prebuilt archive for this machine, if there is one.
platform() {
  case "$(uname -s)/$(uname -m)" in
    Linux/x86_64 | Linux/amd64) echo linux-x86_64 ;;
    Darwin/*) echo macos-universal ;;
    *) return 1 ;;
  esac
}

# FLAGS: the packaging/install.sh options for this installation.
set_flags() { # CHANNEL
  FLAGS=(--channel "$1")
  if ((!PLUGIN)); then FLAGS+=(--no-plugin); fi
  if ((!SERVICE)); then FLAGS+=(--no-service); fi
  if ((!AUTOSTART)); then FLAGS+=(--no-autostart); fi
  if ((!SCHEDULE)); then FLAGS+=(--no-auto-update); fi
  if ((DRY)); then FLAGS+=(--dry-run); fi
  return 0
}

# verify_signature VERSION: SHA256SUMS (in $WORK) is signed by the release key, for this version.
# An update relies on the installed cld; a first install on minisign, when it is there.
verify_signature() {
  local ver=$1 sums="$WORK/SHA256SUMS" sig="$WORK/SHA256SUMS.minisig" cld="$HOME/.local/bin/cld"
  if ! fetch "$DOWNLOAD_URL/v$ver/SHA256SUMS.minisig" "$sig" 2>/dev/null; then
    ((!UPDATING)) || die "release $ver is not signed (SHA256SUMS.minisig missing): update refused"
    warn "release $ver is not signed (SHA256SUMS.minisig missing); only its checksum is checked"
    return 0
  fi
  if ((UPDATING)) && [[ -x $cld ]] && "$cld" verify-release --help >/dev/null 2>&1; then
    CADENCE_MINISIGN_PUBKEY=$PUBKEY "$cld" verify-release "$sums" "$sig" --version "$ver" >/dev/null ||
      die "bad signature on release $ver: update refused"
  elif have minisign; then
    minisign -Vq -P "$PUBKEY" -m "$sums" -x "$sig" || die "bad signature on release $ver"
    grep -qx "trusted comment: cadence v$ver" "$sig" || die "the signature of release $ver is for another release"
  elif ((UPDATING)); then
    die "cannot check the signature of release $ver (the installed cld cannot, and minisign is missing)"
  else
    note "signature not checked (minisign is not installed): HTTPS and SHA256SUMS only"
    return 0
  fi
  note "signature ok (cadence v$ver)"
}

install_prebuilt() { # VERSION PLATFORM
  local ver=$1 plat=$2 name asset want got
  name="cadence-$ver-$plat"
  asset="$name.tar.gz"
  info "Downloading Cadence $ver ($plat)"
  fetch "$DOWNLOAD_URL/v$ver/$asset" "$WORK/$asset" || die "download failed: $DOWNLOAD_URL/v$ver/$asset"
  fetch "$DOWNLOAD_URL/v$ver/SHA256SUMS" "$WORK/SHA256SUMS" || die "download failed: $DOWNLOAD_URL/v$ver/SHA256SUMS"
  verify_signature "$ver"
  want=$(awk -v f="$asset" '$2 == f || $2 == "*" f { print $1 }' "$WORK/SHA256SUMS" | head -n 1)
  [[ -n $want ]] || die "$asset is not listed in SHA256SUMS"
  got=$(sha256 "$WORK/$asset")
  [[ $want == "$got" ]] || die "checksum mismatch for $asset (expected $want, got $got)"
  note "checksum ok ($got)"
  tar -xzf "$WORK/$asset" -C "$WORK"
  [[ -f $WORK/$name/packaging/install.sh && -x $WORK/$name/bin/cld ]] || die "unexpected archive layout in $asset"
  set_flags release
  # stdin: under `curl | bash`, the rest of this script; nothing below may read it.
  CLD_HELP_UPDATING=$UPDATING bash "$WORK/$name/packaging/install.sh" --prebuilt "${FLAGS[@]}" </dev/null
}

install_source() { # VERSION
  local ver=$1 src="$APP_DATA/src"
  have git || die "git is needed to build Cadence from source"
  info "Building Cadence $ver from source (Rust, CMake, Ninja and Qt 6.8+ needed)"
  if ((DRY)); then
    note "[dry-run] git clone --depth 1 --branch v$ver $GIT_URL $src"
    note "[dry-run] $src/packaging/install.sh --channel source"
    return 0
  fi
  mkdir -p "$APP_DATA"
  rm -rf "$src.new"
  git clone --quiet --depth 1 --branch "v$ver" "$GIT_URL" "$src.new" </dev/null
  rm -rf "$src"
  mv "$src.new" "$src"
  set_flags source
  # The build directory survives the next update's fresh clone, so rebuilds are incremental.
  CARGO_TARGET_DIR="$APP_DATA/build" CLD_HELP_UPDATING=$UPDATING bash "$src/packaging/install.sh" "${FLAGS[@]}" </dev/null
}

do_install() { # VERSION
  local plat=""
  if ((!FROM_SOURCE)) && plat=$(platform); then
    install_prebuilt "$1" "$plat"
  else
    if ((!FROM_SOURCE)); then note "no prebuilt release for $(uname -s) $(uname -m)"; fi
    install_source "$1"
  fi
}

notify() {
  if [[ -n ${CLD_HELP_NO_NOTIFY:-} ]]; then return 0; fi
  if [[ $(uname -s) == Darwin ]]; then
    osascript -e "display notification \"$1\" with title \"Cadence\"" >/dev/null 2>&1 || true
  elif have notify-send; then
    notify-send -a Cadence -i cld-help Cadence "$1" >/dev/null 2>&1 || true
  fi
  return 0
}

take_lock() {
  mkdir -p "$STATE_DIR"
  if mkdir "$STATE_DIR/update.lock" 2>/dev/null; then
    LOCK="$STATE_DIR/update.lock"
    return 0
  fi
  # A lock older than two hours belongs to a run that died.
  if [[ -n $(find "$STATE_DIR/update.lock" -maxdepth 0 -mmin +120 2>/dev/null) ]]; then
    rmdir "$STATE_DIR/update.lock" 2>/dev/null || true
    if mkdir "$STATE_DIR/update.lock" 2>/dev/null; then
      LOCK="$STATE_DIR/update.lock"
      return 0
    fi
  fi
  note "another update is running"
  exit 0
}

need_tools() {
  local t
  for t in curl tar; do have "$t" || die "$t is needed"; done
  have sha256sum || have shasum || die "sha256sum (or shasum) is needed"
}

require_conf() {
  [[ -f $CONF ]] && return 0
  if ((AUTO)); then exit 0; fi
  die "Cadence was not installed by this installer ($CONF is missing). Install it with:
    curl -fsSL https://raw.githubusercontent.com/$REPO/main/install.sh | bash"
}

scheduler_installed() {
  if [[ $(uname -s) == Darwin ]]; then
    [[ -f $HOME/Library/LaunchAgents/io.github.lightzirconite.cld-help.update.plist ]]
  else
    [[ -f $CONFIG_HOME/systemd/user/cld-help-update.timer ]]
  fi
}

# ---------------------------------------------------------------------------------------------
# Modes
# ---------------------------------------------------------------------------------------------
mode_install() {
  local ver=$WANT
  SCHEDULE=$AUTO_UPDATE
  need_tools
  if [[ -z $ver ]]; then
    info "Looking for the latest release of $REPO"
    ver=$(latest_version) || die "could not find the latest release of $REPO (no network, or no release yet)"
  fi
  ((DRY)) && info "Dry run: nothing will be changed."
  WORK=$(mktemp -d "${TMPDIR:-/tmp}/cadence.XXXXXX")
  do_install "$ver"
  local t
  t=$(now)
  state_set "last_check=$t" "last_ok=$t" "latest=$ver" "result=installed" "error="
  if ((!DRY)); then
    echo
    info "Cadence $ver is installed."
    note "Check it: cld doctor    Open it: cld-help    Updates: cld update --check"
  fi
}

mode_update() {
  local channel installed latest rc t
  require_conf
  channel=$(conf_get CHANNEL dev)
  installed=$(conf_get VERSION 0)
  if [[ $channel == dev ]]; then
    if ((!AUTO)); then
      info "Cadence $installed was installed from a working copy ($(conf_get SOURCE_DIR '?'))."
      note "Update it there: git pull, then packaging/install.sh"
    fi
    return 0
  fi
  if ((AUTO)); then
    [[ $(conf_get AUTO_UPDATE 1) == 1 ]] || return 0
    t=$(state_get last_check 0)
    if (($(now) - t < CHECK_EVERY)); then return 0; fi
  fi
  need_tools
  take_lock
  PLUGIN=$(conf_get PLUGIN 1) SERVICE=$(conf_get SERVICE 1) AUTOSTART=$(conf_get AUTOSTART 1)
  if scheduler_installed; then SCHEDULE=1; else SCHEDULE=0; fi
  if [[ $channel == source ]]; then FROM_SOURCE=1; fi
  t=$(now)
  if ! latest=$(latest_version); then
    state_set "last_check=$t" "result=error" "error=$(oneline "could not reach $API_URL")"
    die "could not find the latest release of $REPO (network?)"
  fi
  if ! version_gt "$latest" "$installed"; then
    state_set "last_check=$t" "last_ok=$t" "latest=$latest" "result=current" "error="
    if ((!AUTO)); then info "Cadence $installed is up to date."; fi
    return 0
  fi
  info "Updating Cadence $installed -> $latest"
  WORK=$(mktemp -d "${TMPDIR:-/tmp}/cadence.XXXXXX")
  UPDATING=1
  # Keep the working cld: if the new one does not start, it comes back.
  local bin="$HOME/.local/bin" f
  mkdir -p "$WORK/previous"
  for f in cld cld-help; do
    if [[ -f $bin/$f ]]; then cp -p "$bin/$f" "$WORK/previous/$f"; fi
  done
  set +e
  (
    set -e
    do_install "$latest"
  )
  rc=$?
  set -e
  if ((rc == 0)) && ! "$bin/cld" --version >/dev/null 2>&1; then
    warn "the new cld does not start: putting Cadence $installed back"
    for f in cld cld-help; do
      if [[ -f $WORK/previous/$f ]]; then cp -p "$WORK/previous/$f" "$bin/$f.new.$$" && mv -f "$bin/$f.new.$$" "$bin/$f"; fi
    done
    kv_set "$CONF" "VERSION=$installed"
    rc=97
  fi
  if ((rc != 0)); then
    state_set "last_check=$t" "latest=$latest" "result=error" "error=$(oneline "installing $latest failed (exit $rc)")"
    die "installing Cadence $latest failed (see above); cld doctor shows what is installed"
  fi
  state_set "last_check=$t" "last_ok=$t" "latest=$latest" "result=updated" "error="
  info "Cadence is now $latest."
  notify "Cadence updated to $latest"
}

mode_check() {
  local installed latest t auto
  need_tools
  installed=$(conf_get VERSION "")
  if [[ -z $installed ]] && have cld; then installed=$(cld --version 2>/dev/null | awk '{print $NF}'); fi
  t=$(now)
  if ! latest=$(latest_version); then
    [[ -f $CONF ]] && state_set "last_check=$t" "result=error" "error=$(oneline "could not reach $API_URL")"
    die "could not find the latest release of $REPO (network?)"
  fi
  if [[ ! -f $CONF ]]; then
    auto="not installed (Cadence was not installed by this installer)"
  elif [[ $(conf_get CHANNEL dev) == dev ]]; then
    auto="off (installed from a working copy: git pull, then packaging/install.sh)"
  elif [[ $(conf_get AUTO_UPDATE 1) != 1 ]] && scheduler_installed; then
    auto="off (cld update --enable-auto turns them back on)"
  elif [[ $(conf_get AUTO_UPDATE 1) != 1 ]]; then
    auto="off (no daily check: installed with --no-service or --no-auto-update)"
  elif scheduler_installed; then
    auto="on (checked once a day)"
  else
    auto="on, but the daily check is not scheduled (reinstall to add it)"
  fi
  printf 'Installed version:  %s\n' "${installed:-none}"
  printf 'Latest release:     %s\n' "$latest"
  printf 'Automatic updates:  %s\n' "$auto"
  if [[ -n $installed ]] && version_gt "$latest" "$installed"; then
    [[ -f $CONF ]] && state_set "last_check=$t" "last_ok=$t" "latest=$latest" "result=available" "error="
    echo "An update is available: run cld update"
  else
    [[ -f $CONF ]] && state_set "last_check=$t" "last_ok=$t" "latest=$latest" "result=current" "error="
    echo "Up to date."
  fi
  return 0
}

mode_toggle() { # 1 | 0
  require_conf
  kv_set "$CONF" "AUTO_UPDATE=$1"
  if (($1)); then
    info "Automatic updates are on."
    scheduler_installed || warn "the daily check is not scheduled: reinstall Cadence to add it"
  else
    info "Automatic updates are off; cld update still updates Cadence."
  fi
}

case $MODE in
  install) mode_install ;;
  update) mode_update ;;
  check) mode_check ;;
  enable) mode_toggle 1 ;;
  disable) mode_toggle 0 ;;
esac
