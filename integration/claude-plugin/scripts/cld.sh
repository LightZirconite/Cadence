#!/bin/sh
# Locate the `cld` binary and run it with the given arguments.
# Order: $CLD_BIN (development override), ~/.local/bin/cld, then `cld` on PATH.
# Exit status 127 (and one line on stderr) when the binary is not installed.
c="${CLD_BIN:-}"
if [ -z "$c" ] || [ ! -x "$c" ]; then
  c="${HOME:-}/.local/bin/cld"
fi
if [ ! -x "$c" ]; then
  c=$(command -v cld 2>/dev/null) || c=""
fi
if [ -z "$c" ]; then
  # French when the user's language is French (CADENCE_LANG, else the locale), English otherwise.
  case "${CADENCE_LANG:-${LC_ALL:-${LC_MESSAGES:-${LANG:-}}}}" in
    fr*) echo "cld introuvable" >&2 ;;
    *) echo "cld not found" >&2 ;;
  esac
  exit 127
fi
exec "$c" "$@"
