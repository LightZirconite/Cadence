#!/usr/bin/env bash
# Builds the release archive of Cadence for this machine, the one install.sh downloads.
#
#   packaging/bundle.sh --cld PATH --app PATH [--version X.Y.Z] [--out DIR]
#
#   --cld      the collector (cargo build --release -p cld-core; on macOS, a universal binary)
#   --app      Linux: the cld-help binary built against Qt; macOS: the cld-help.app bundle
#   --version  defaults to the version in crates/cld-core/Cargo.toml
#   --out      defaults to dist/
#
# Linux: the archive carries the Qt the app was built with (the libraries ldd finds, the plugins
#   it needs, the QML modules qmlimportscanner lists, with RUNPATHs relative to the bundle), so it
#   runs on a machine without Qt. Qt is found through QMAKE, $QT_ROOT_DIR/bin/qmake, qmake6 or
#   qmake. Needs patchelf and python3.
# macOS: macdeployqt copies Qt into the bundle, which is then signed ad hoc.
#
# Prints the path of <out>/cadence-<version>-<platform>.tar.gz on stdout.
set -euo pipefail

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
CLD="" APP="" VERSION="" OUT="$ROOT/dist"
while (($#)); do
  case "$1" in
    --cld) CLD=$2 && shift ;;
    --app) APP=$2 && shift ;;
    --version) VERSION=${2#v} && shift ;;
    --out) OUT=$2 && shift ;;
    -h | --help)
      awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 { exit }' "${BASH_SOURCE[0]}"
      exit 0
      ;;
    *)
      echo "unknown option: $1" >&2
      exit 2
      ;;
  esac
  shift
done

log() { printf '==> %s\n' "$*" >&2; }
warn() { printf 'warning: %s\n' "$*" >&2; }
die() {
  printf 'error: %s\n' "$*" >&2
  exit 1
}
have() { command -v "$1" >/dev/null 2>&1; }

[[ -n $CLD && -x $CLD ]] || die "--cld: not an executable: ${CLD:-(missing)}"
[[ -n $APP && -e $APP ]] || die "--app: not found: ${APP:-(missing)}"
[[ -n $VERSION ]] || VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/crates/cld-core/Cargo.toml" | head -n 1)
[[ $VERSION =~ ^[0-9]+\.[0-9]+\.[0-9]+ ]] || die "bad version: $VERSION"

find_qmake() {
  local q
  for q in "${QMAKE:-}" "${QT_ROOT_DIR:+$QT_ROOT_DIR/bin/qmake}" qmake6 qmake; do
    [[ -n $q ]] || continue
    if have "$q" && [[ $("$q" -query QT_VERSION 2>/dev/null) == 6.* ]]; then
      command -v "$q"
      return 0
    fi
  done
  return 1
}
QMAKE=$(find_qmake) || die "no Qt 6 qmake found (set QMAKE=/path/to/qmake)"
log "Qt $("$QMAKE" -query QT_VERSION) from $("$QMAKE" -query QT_INSTALL_PREFIX)"

case "$(uname -s)" in
  Linux) PLATFORM="linux-$(uname -m)" ;;
  Darwin)
    if [[ $(lipo -archs "$CLD") == *x86_64* && $(lipo -archs "$CLD") == *arm64* ]]; then
      PLATFORM=macos-universal
    else
      PLATFORM="macos-$(uname -m)"
    fi
    ;;
  *) die "unsupported system: $(uname -s)" ;;
esac
NAME="cadence-$VERSION-$PLATFORM"
mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)
STAGE="$OUT/$NAME"
rm -rf "$STAGE" "$OUT/$NAME.tar.gz"
mkdir -p "$STAGE/bin"

# ---------------------------------------------------------------------------------------------
# Linux: Qt next to the app
# ---------------------------------------------------------------------------------------------
# set_rpath FILE RPATH: only when it differs (Qt's own files already carry the right one).
set_rpath() {
  local cur
  cur=$(patchelf --print-rpath "$1" 2>/dev/null || true)
  [[ $cur == "$2" ]] || patchelf --set-rpath "$2" "$1"
}

deploy_qt_linux() { # APPDIR (holding bin/cld-help)
  local appdir=$1 qlibs qplugins qqml qlibexec spec f rel name path changed sysqt=0 depth up
  have patchelf || die "patchelf is needed"
  have python3 || die "python3 is needed"
  qlibs=$(cd "$("$QMAKE" -query QT_INSTALL_LIBS)" && pwd -P)
  qplugins=$("$QMAKE" -query QT_INSTALL_PLUGINS)
  qqml=$("$QMAKE" -query QT_INSTALL_QML)
  qlibexec=$("$QMAKE" -query QT_INSTALL_LIBEXECS)
  # A distribution's Qt lives among every other library: bundle only Qt's own (and ICU).
  case "$qlibs" in /usr/lib | /usr/lib64 | /usr/lib/*-linux-gnu | /lib | /lib64) sysqt=1 ;; esac

  log "Qt plugins"
  for spec in 'platforms/libqxcb.so' 'platforms/libqwayland*.so' 'platforms/libqoffscreen.so' \
    'platforminputcontexts/libcomposeplatforminputcontextplugin.so' 'platforminputcontexts/libibusplatforminputcontextplugin.so' 'xcbglintegrations/*.so' \
    'wayland-shell-integration/*.so' 'wayland-decoration-client/*.so' 'wayland-graphics-integration-client/*.so' \
    'imageformats/libqsvg.so' 'imageformats/libqico.so' 'imageformats/libqjpeg.so' 'imageformats/libqgif.so' \
    'iconengines/libqsvgicon.so' 'platformthemes/libqxdgdesktopportal.so'; do
    for f in "$qplugins"/$spec; do
      [[ -f $f ]] || continue
      rel=${f#"$qplugins"/}
      mkdir -p "$appdir/plugins/$(dirname "$rel")"
      cp -L "$f" "$appdir/plugins/$rel"
    done
  done
  [[ -f $appdir/plugins/platforms/libqxcb.so ]] || warn "no xcb platform plugin in $qplugins"
  ls "$appdir"/plugins/platforms/libqwayland*.so >/dev/null 2>&1 || warn "no Wayland platform plugin in $qplugins"

  log "QML modules"
  "$qlibexec/qmlimportscanner" -rootPath "$ROOT/app/qml" -importPath "$qqml" >"$STAGE/.imports.json"
  python3 - "$STAGE/.imports.json" "$qqml" >"$STAGE/.modules" <<'EOF'
import json, os, sys
root = os.path.realpath(sys.argv[2])
seen = set()
for m in json.load(open(sys.argv[1])):
    p = m.get("path")
    if m.get("type") != "module" or not p:
        continue
    p = os.path.realpath(p)
    if p.startswith(root + os.sep) and p not in seen:
        seen.add(p)
        print(os.path.relpath(p, root))
EOF
  while IFS= read -r rel; do
    mkdir -p "$appdir/qml/$rel"
    find "$qqml/$rel" -maxdepth 1 \( -type f -o -type l \) ! -name '*.debug' -exec cp -L {} "$appdir/qml/$rel/" \;
    printf '    %s\n' "$rel" >&2
  done <"$STAGE/.modules"
  rm -f "$STAGE/.imports.json" "$STAGE/.modules"
  [[ -f $appdir/qml/QtQuick/qmldir ]] || die "qmlimportscanner found no QtQuick module"

  log "Qt libraries"
  mkdir -p "$appdir/lib"
  changed=1
  while ((changed)); do
    changed=0
    while IFS= read -r f; do
      while read -r name path; do
        if [[ $path == not ]]; then
          case "$name" in libQt6* | libicu*) die "$f needs $name, which is not found" ;; esac
          warn "$(basename "$f") needs $name, missing on this machine (a system library)"
          continue
        fi
        [[ -e $appdir/lib/$name ]] && continue
        case "$name" in
          libQt6* | libicu*) ;;
          *)
            ((sysqt)) && continue
            [[ $(cd "$(dirname "$path")" && pwd -P) == "$qlibs" ]] || continue
            ;;
        esac
        cp -L "$path" "$appdir/lib/$name"
        changed=1
      done < <(LD_LIBRARY_PATH="$appdir/lib:$qlibs" ldd "$f" 2>/dev/null | awk '$2 == "=>" { print $1, $3 }')
    done < <(printf '%s\n' "$appdir/bin/cld-help"; find "$appdir/lib" "$appdir/plugins" "$appdir/qml" -type f -name '*.so*')
  done

  log "RUNPATHs and qt.conf"
  # shellcheck disable=SC2016 # $ORIGIN is for the dynamic loader
  set_rpath "$appdir/bin/cld-help" '$ORIGIN/../lib'
  for f in "$appdir"/lib/*.so*; do
    # shellcheck disable=SC2016
    set_rpath "$f" '$ORIGIN'
  done
  while IFS= read -r f; do
    rel=$(dirname "${f#"$appdir"/}")
    depth=$(printf '%s' "$rel" | awk -F/ '{ print NF }')
    up=$(printf '../%.0s' $(seq 1 "$depth"))
    set_rpath "$f" "\$ORIGIN/${up}lib"
  done < <(find "$appdir/plugins" "$appdir/qml" -type f -name '*.so')
  printf '[Paths]\nPrefix = ..\n' >"$appdir/bin/qt.conf"

  # Nothing may still come from the Qt installation, or be missing.
  local unresolved
  unresolved=$(env -u LD_LIBRARY_PATH ldd "$appdir/bin/cld-help" | awk '/not found/ || index($0, q) { print }' q="$qlibs/" || true)
  if ((!sysqt)) && [[ -n $unresolved ]]; then die "cld-help still needs: $unresolved"; fi
  du -sh "$appdir" >&2
}

# ---------------------------------------------------------------------------------------------
# macOS: Qt inside the bundle
# ---------------------------------------------------------------------------------------------
deploy_qt_macos() { # BUNDLE
  local bundle=$1 bins qlibs
  bins=$("$QMAKE" -query QT_INSTALL_BINS)
  qlibs=$("$QMAKE" -query QT_INSTALL_LIBS)
  log "macdeployqt"
  "$bins/macdeployqt" "$bundle" -qmldir="$ROOT/app/qml" -always-overwrite -verbose=1 >&2
  if otool -L "$bundle/Contents/MacOS/cld-help" | grep -F "$qlibs" >&2; then
    die "the app still links to the Qt installation"
  fi
  log "ad hoc signature"
  codesign --force --deep --sign - "$bundle"
  codesign --verify --deep --strict "$bundle"
  log "architectures: $(lipo -archs "$bundle/Contents/MacOS/cld-help")"
  du -sh "$bundle" >&2
}

# ---------------------------------------------------------------------------------------------
log "Staging $NAME"
printf '%s\n' "$VERSION" >"$STAGE/VERSION"
cp "$ROOT/install.sh" "$ROOT/README.md" "$ROOT/LICENSE" "$STAGE/"
cp "$CLD" "$STAGE/bin/cld"
chmod 755 "$STAGE/bin/cld" "$STAGE/install.sh"

# Installer files only: not this script.
mkdir -p "$STAGE/packaging"
(cd "$ROOT/packaging" && tar -cf - --exclude=bundle.sh .) | (cd "$STAGE/packaging" && tar -xf -)

# The Claude plugin, as packaging/install.sh copies it (without its tests).
mkdir -p "$STAGE/integration"
cp -R "$ROOT/integration/.claude-plugin" "$ROOT/integration/claude-plugin" "$STAGE/integration/"
rm -rf "$STAGE/integration/claude-plugin/tests"

if [[ $(uname -s) == Darwin ]]; then
  [[ -d $APP && -x $APP/Contents/MacOS/cld-help ]] || die "--app: not an app bundle: $APP"
  ditto "$APP" "$STAGE/cld-help.app"
  deploy_qt_macos "$STAGE/cld-help.app"
  codesign --force --sign - "$STAGE/bin/cld"
else
  [[ -f $APP && -x $APP ]] || die "--app: not an executable: $APP"
  mkdir -p "$STAGE/app/bin"
  cp "$APP" "$STAGE/app/bin/cld-help"
  deploy_qt_linux "$STAGE/app"
fi

log "Archive"
# COPYFILE_DISABLE: no AppleDouble ._ files from macOS's tar.
COPYFILE_DISABLE=1 tar -C "$OUT" -czf "$OUT/$NAME.tar.gz" "$NAME"
rm -rf "$STAGE"
ls -l "$OUT/$NAME.tar.gz" >&2
printf '%s\n' "$OUT/$NAME.tar.gz"
