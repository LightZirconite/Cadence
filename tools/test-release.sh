#!/usr/bin/env bash
# End-to-end test of a release archive: install.sh installs it from a local copy of the GitHub
# releases (file:// URLs), then the automatic update moves it to a newer (repacked) release,
# a release with a bad checksum, a bad signature or none is refused, and the installed uninstaller
# removes everything. Releases are signed with a throwaway key (minisign, or rsign from rsign2).
#
#   tools/test-release.sh dist/cadence-X.Y.Z-<platform>.tar.gz [--no-service]
#
# It installs for the current $HOME: run it on a CI machine, or with HOME pointing at an empty
# directory (and --no-service, so that no systemd unit or launchd agent of yours is touched).
# With the service, the scheduled job itself (systemd unit, launchd agent) does the update.
set -euo pipefail

TARBALL=${1:?usage: tools/test-release.sh TARBALL [--no-service]}
SERVICE=1
[[ ${2:-} == --no-service ]] && SERVICE=0
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
TARBALL=$(cd "$(dirname "$TARBALL")" && pwd)/$(basename "$TARBALL")
ASSET=$(basename "$TARBALL")
PLATFORM=${ASSET#cadence-*-}
PLATFORM=${PLATFORM%.tar.gz}
VER=${ASSET#cadence-}
VER=${VER%-"$PLATFORM".tar.gz}
VER2="${VER%.*}.$((${VER##*.} + 1))"
VER3="${VER%.*}.$((${VER##*.} + 2))"
MACOS=0
[[ $(uname -s) == Darwin ]] && MACOS=1

export CLD_HELP_NO_NOTIFY=1
# The checks below read the French texts of `cld doctor`: do not depend on the machine locale.
export CADENCE_LANG=fr
WORK=$(mktemp -d "${TMPDIR:-/tmp}/cadence-test.XXXXXX")
trap 'rm -rf "$WORK"' EXIT
export CADENCE_API_URL="file://$WORK/api"
export CADENCE_DOWNLOAD_URL="file://$WORK/download"

# A throwaway signing key, in place of the release key.
if command -v minisign >/dev/null; then
  # Ed25519, like the release key: minisign 2 makes SLH-DSA keys (and .minisig2 files) without -E,
  # an option that earlier versions do not have.
  minisign -G -E -W -p "$WORK/test.pub" -s "$WORK/test.key" >/dev/null 2>&1 ||
    minisign -G -W -p "$WORK/test.pub" -s "$WORK/test.key" >/dev/null
  sign() { minisign -S -s "$WORK/test.key" -m "$1" -t "$2" >/dev/null </dev/null; }
elif command -v rsign >/dev/null; then
  rsign generate -E -W -p "$WORK/test.pub" -s "$WORK/test.key" >/dev/null
  sign() { rsign sign -W -s "$WORK/test.key" -t "$2" "$1" >/dev/null; }
else
  printf 'minisign (or rsign) is needed to sign the test releases\n' >&2
  exit 1
fi
CADENCE_MINISIGN_PUBKEY=$(tail -n 1 "$WORK/test.pub")
export CADENCE_MINISIGN_PUBKEY
BIN="$HOME/.local/bin"
DATA="${XDG_DATA_HOME:-$HOME/.local/share}/cld-help"
CONF="${XDG_CONFIG_HOME:-$HOME/.config}/cld-help/install.conf"
STATE="${XDG_STATE_HOME:-$HOME/.local/state}/cld-help/update.state"
UNITS="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
AGENT=io.github.lightzirconite.cld-help

step() { printf '\n\033[1m### %s\033[0m\n' "$*"; }
ok() { printf 'ok   %s\n' "$*"; }
fail() {
  printf 'FAIL %s\n' "$*" >&2
  exit 1
}
check() { if eval "$2"; then ok "$1"; else fail "$1"; fi; }
kv() { sed -n "s/^$2=//p" "$1" 2>/dev/null | tail -n 1; }
doctor_check() { # ID → "ok|detail"
  "$BIN/cld" api doctor | python3 -c '
import json, sys
c = {c["id"]: c for c in json.load(sys.stdin)["checks"]}[sys.argv[1]]
print(("ok" if c["ok"] else "ko") + "|" + c["detail"])' "$1"
}

# publish VERSION ARCHIVE: a release in the local copy of GitHub, and the latest one.
publish() {
  local dir="$WORK/download/v$1"
  mkdir -p "$dir" "$WORK/api/releases"
  cp "$2" "$dir/"
  (cd "$dir" && for f in *.tar.gz; do
    if command -v sha256sum >/dev/null; then sha256sum "$f"; else shasum -a 256 "$f"; fi
  done >SHA256SUMS)
  sign "$dir/SHA256SUMS" "cadence v$1"
  [[ -s $dir/SHA256SUMS.minisig ]] || fail "the signing tool did not write SHA256SUMS.minisig"
  printf '{\n  "tag_name": "v%s",\n  "name": "Cadence %s"\n}\n' "$1" "$1" >"$WORK/api/releases/latest"
}

# repack VERSION: the archive under test, presented as another version.
repack() {
  local out="$WORK/repack/$1"
  rm -rf "$out"
  mkdir -p "$out"
  tar -xzf "$TARBALL" -C "$out"
  mv "$out/cadence-$VER-$PLATFORM" "$out/cadence-$1-$PLATFORM"
  printf '%s\n' "$1" >"$out/cadence-$1-$PLATFORM/VERSION"
  COPYFILE_DISABLE=1 tar -C "$out" -czf "$out/cadence-$1-$PLATFORM.tar.gz" "cadence-$1-$PLATFORM"
  printf '%s' "$out/cadence-$1-$PLATFORM.tar.gz"
}

# Let the scheduled job see the local releases (it does not inherit this shell's environment).
if ((SERVICE)); then
  if ((MACOS)); then
    launchctl setenv CADENCE_API_URL "$CADENCE_API_URL"
    launchctl setenv CADENCE_DOWNLOAD_URL "$CADENCE_DOWNLOAD_URL"
    launchctl setenv CLD_HELP_NO_NOTIFY 1
    launchctl setenv CADENCE_MINISIGN_PUBKEY "$CADENCE_MINISIGN_PUBKEY"
    launchctl setenv CADENCE_LANG "$CADENCE_LANG"
  else
    systemctl --user set-environment CADENCE_API_URL="$CADENCE_API_URL" CADENCE_DOWNLOAD_URL="$CADENCE_DOWNLOAD_URL" CLD_HELP_NO_NOTIFY=1 CADENCE_MINISIGN_PUBKEY="$CADENCE_MINISIGN_PUBKEY" CADENCE_LANG="$CADENCE_LANG"
  fi
fi
flags=(--no-plugin)
((SERVICE)) || flags+=(--no-service)

step "Install Cadence $VER ($PLATFORM) with install.sh"
publish "$VER" "$TARBALL"
bash "$ROOT/install.sh" --dry-run "${flags[@]}" >/dev/null
check "a dry run changes nothing" '[[ ! -e $BIN/cld && ! -e $CONF ]]'
bash "$ROOT/install.sh" "${flags[@]}"
check "cld runs" '"$BIN/cld" --version'
check "install.conf records a release install of $VER" '[[ $(kv "$CONF" CHANNEL) == release && $(kv "$CONF" VERSION) == "$VER" ]]'
check "update.state records the install" '[[ $(kv "$STATE" result) == installed && $(kv "$STATE" latest) == "$VER" ]]'
check "the updater and the uninstaller are installed" '[[ -x $DATA/update.sh && -x $DATA/uninstall.sh ]]'
if ((MACOS)); then
  check "Cadence.app is installed" '[[ -x $HOME/Applications/Cadence.app/Contents/MacOS/cld-help ]]'
  check "the bundle's signature is valid" 'codesign --verify --deep --strict "$HOME/Applications/Cadence.app"'
else
  check "the app is installed under app/$VER" '[[ -x $DATA/app/$VER/bin/cld-help ]]'
  check "cld-help is the wrapper of the bundled app" 'grep -q "app/$VER/bin/cld-help" "$BIN/cld-help"'
fi
mkdir -p "$WORK/shots"
# Linux CI machines have no display; a Mac runner has its window server (and no offscreen plugin).
((MACOS)) || export QT_QPA_PLATFORM=${QT_QPA_PLATFORM:-offscreen}
"$BIN/cld-help" --fixture "$ROOT/fixtures/on_track" --screenshot "$WORK/shots/overview.png" --page overview --size 1280x800
check "the installed app renders a page" '[[ -s $WORK/shots/overview.png ]]'
"$BIN/cld" doctor
if ((SERVICE)); then
  if ((MACOS)); then
    check "the update agent is loaded" 'launchctl print "gui/$(id -u)/$AGENT.update" >/dev/null'
  else
    check "the update timer is enabled" 'systemctl --user is-enabled --quiet cld-help-update.timer'
    for _ in $(seq 1 20); do systemctl --user is-active --quiet cld-help.service && break; sleep 1; done
    if ! systemctl --user is-active --quiet cld-help.service; then
      systemctl --user status cld-help.service --no-pager || true
      journalctl --user -u cld-help -n 40 --no-pager || true
    fi
    check "the collector runs" 'systemctl --user is-active --quiet cld-help.service'
    systemctl --user list-timers cld-help-update.timer --no-pager
  fi
  check "doctor: automatic updates are on" '[[ $(doctor_check updates) == "ok|actives"* ]]'
else
  check "doctor: updates are reported" '[[ $(doctor_check updates) == ok* ]]'
fi
out=$("$BIN/cld" update --check)
printf '%s\n' "$out"
check "cld update --check: up to date" 'printf "%s" "$out" | grep -q "Up to date."'

step "Automatic update to $VER2"
publish "$VER2" "$(repack "$VER2")"
out=$("$BIN/cld" update --check)
check "cld update --check sees $VER2" 'printf "%s" "$out" | grep -q "An update is available"'
# The daily job skips a run less than 12 hours after the last check: forget it.
grep -v '^last_check=' "$STATE" >"$STATE.tmp" && mv "$STATE.tmp" "$STATE"
if ((SERVICE)) && ((MACOS)); then
  launchctl kickstart -k "gui/$(id -u)/$AGENT.update"
  for _ in $(seq 1 180); do
    [[ $(kv "$CONF" VERSION) == "$VER2" && $(kv "$STATE" result) == updated ]] && break
    sleep 1
  done
  cat "${XDG_STATE_HOME:-$HOME/.local/state}/cld-help/update.log" || true
elif ((SERVICE)); then
  systemctl --user start cld-help-update.service || {
    journalctl --user -u cld-help-update -n 80 --no-pager
    fail "the update service failed"
  }
  journalctl --user -u cld-help-update -n 40 --no-pager || true
else
  # No scheduled job without the service: the manual update.
  "$BIN/cld" update
fi
check "the update installed $VER2" '[[ $(kv "$CONF" VERSION) == "$VER2" && $(kv "$STATE" result) == updated ]]'
check "the install options survive the update" '[[ $(kv "$CONF" PLUGIN) == 0 && $(kv "$CONF" SERVICE) == "$SERVICE" ]]'
if ((!MACOS)); then
  check "the new app is in app/$VER2, the previous one kept" '[[ -x $DATA/app/$VER2/bin/cld-help && -x $DATA/app/$VER/bin/cld-help ]]'
  check "cld-help now starts $VER2" 'grep -q "app/$VER2/bin/cld-help" "$BIN/cld-help"'
fi
if ((SERVICE)) && ((!MACOS)); then
  check "the collector runs after the update" 'systemctl --user is-active --quiet cld-help.service'
  check "the timer is still enabled" 'systemctl --user is-enabled --quiet cld-help-update.timer'
fi
if ((SERVICE)) && ((MACOS)); then
  check "the collector agent runs after the update" 'launchctl print "gui/$(id -u)/$AGENT" | grep -q "state = running"'
fi
if ((SERVICE)); then
  before=$(kv "$STATE" last_check)
  bash "$DATA/update.sh" --update --auto
  check "a second automatic run within 12 hours does nothing" '[[ $(kv "$STATE" last_check) == "$before" ]]'
fi

step "A release with a bad checksum is refused"
publish "$VER3" "$(repack "$VER3")"
printf '%064d  %s\n' 0 "cadence-$VER3-$PLATFORM.tar.gz" >"$WORK/download/v$VER3/SHA256SUMS"
sign "$WORK/download/v$VER3/SHA256SUMS" "cadence v$VER3"
if bash "$DATA/update.sh" --update; then fail "the update with a bad checksum succeeded"; fi
check "the installed version is unchanged" '[[ $(kv "$CONF" VERSION) == "$VER2" ]]'
check "update.state records the error" '[[ $(kv "$STATE" result) == error ]]'

step "A release with a bad signature, another release's signature or none is refused"
publish "$VER3" "$(repack "$VER3")"
printf '\n' >>"$WORK/download/v$VER3/SHA256SUMS"
if bash "$DATA/update.sh" --update; then fail "the update with a bad signature succeeded"; fi
check "bad signature: the installed version is unchanged" '[[ $(kv "$CONF" VERSION) == "$VER2" ]]'
publish "$VER3" "$(repack "$VER3")"
sign "$WORK/download/v$VER3/SHA256SUMS" "cadence v$VER2"
if bash "$DATA/update.sh" --update; then fail "the update signed for $VER2 succeeded"; fi
check "signature of another release: the installed version is unchanged" '[[ $(kv "$CONF" VERSION) == "$VER2" ]]'
publish "$VER3" "$(repack "$VER3")"
rm "$WORK/download/v$VER3/SHA256SUMS.minisig"
if bash "$DATA/update.sh" --update; then fail "the unsigned update succeeded"; fi
check "no signature: the installed version is unchanged" '[[ $(kv "$CONF" VERSION) == "$VER2" ]]'
check "update.state records the error" '[[ $(kv "$STATE" result) == error ]]'

step "A release whose cld does not start is rolled back"
broken=$(repack "$VER3")
rm -rf "$WORK/broken" && mkdir -p "$WORK/broken" && tar -xzf "$broken" -C "$WORK/broken"
printf '#!/bin/sh\nexit 1\n' >"$WORK/broken/cadence-$VER3-$PLATFORM/bin/cld"
COPYFILE_DISABLE=1 tar -C "$WORK/broken" -czf "$broken" "cadence-$VER3-$PLATFORM"
publish "$VER3" "$broken"
if bash "$DATA/update.sh" --update; then fail "the update to a broken cld succeeded"; fi
check "the previous cld is back and runs" '"$BIN/cld" --version'
check "install.conf still records $VER2" '[[ $(kv "$CONF" VERSION) == "$VER2" ]]'

step "Turn automatic updates off and on"
"$BIN/cld" update --disable-auto
check "install.conf: AUTO_UPDATE=0" '[[ $(kv "$CONF" AUTO_UPDATE) == 0 ]]'
check "doctor: updates are off" '[[ $(doctor_check updates) == "ok|désactivées"* ]]'
if ((SERVICE)); then
  "$BIN/cld" update --enable-auto
  check "install.conf: AUTO_UPDATE=1" '[[ $(kv "$CONF" AUTO_UPDATE) == 1 ]]'
  check "doctor: automatic updates are on again" '[[ $(doctor_check updates) == "ok|actives"* ]]'
fi

step "Uninstall with the installed uninstaller"
bash "$DATA/uninstall.sh" --purge --yes --no-plugin
check "binaries, app, updater and data are gone" '[[ ! -e $BIN/cld && ! -e $BIN/cld-help && ! -e $DATA/app && ! -e $DATA/update.sh && ! -e $CONF && ! -e $DATA/cld.db ]]'
if ((MACOS)); then
  check "the agents and the app are gone" '[[ ! -e $HOME/Library/LaunchAgents/$AGENT.update.plist && ! -e $HOME/Applications/Cadence.app ]] && ! launchctl print "gui/$(id -u)/$AGENT.update" >/dev/null 2>&1'
else
  check "the units are gone" '[[ ! -e $UNITS/cld-help-update.timer && ! -e $UNITS/cld-help.service && ! -e $UNITS/cld-help.service.d ]]'
fi
printf '\nAll release checks passed (%s, %s -> %s).\n' "$PLATFORM" "$VER" "$VER2"
