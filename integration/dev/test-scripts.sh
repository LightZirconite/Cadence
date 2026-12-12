#!/bin/sh
# Tests the plugin's shell scripts (scripts/cld.sh, scripts/session-start.sh) against fake-cld.
# Touches nothing outside a temporary directory. Usage: test-scripts.sh [scratch-dir]
set -u
here=$(cd "$(dirname "$0")" && pwd)
scripts=$(cd "$here/../claude-plugin/scripts" && pwd)
tmp="${1:-$(mktemp -d)}"; mkdir -p "$tmp/home/.local/bin" "$tmp/path" "$tmp/empty"
fail=0
ok() { printf 'ok   %s\n' "$1"; }
ko() { printf 'FAIL %s\n' "$1"; fail=1; }
check() { if eval "$2"; then ok "$1"; else ko "$1"; fi; }

cp "$here/fake-cld" "$tmp/path/cld"
export FAKE_CLD_LOG="$tmp/log"; : > "$FAKE_CLD_LOG"
clean() { p=$1; shift; env -i PATH="/usr/bin:/bin:$p" HOME="$tmp/home" FAKE_CLD_LOG="$FAKE_CLD_LOG" "$@"; }

# 1. resolution order: CLD_BIN, ~/.local/bin/cld, PATH, nothing.
out=$(clean "$tmp/path" sh "$scripts/cld.sh" status); check "cld.sh finds cld on PATH" '[ "$out" != "" ]'
printf '#!/bin/sh\necho from-home\n' > "$tmp/home/.local/bin/cld"; chmod +x "$tmp/home/.local/bin/cld"
out=$(clean "$tmp/path" sh "$scripts/cld.sh" status); check "~/.local/bin/cld wins over PATH" '[ "$out" = "from-home" ]'
printf '#!/bin/sh\necho from-env\n' > "$tmp/envcld"; chmod +x "$tmp/envcld"
out=$(env -i PATH=/usr/bin:/bin HOME="$tmp/home" CLD_BIN="$tmp/envcld" sh "$scripts/cld.sh" status); check "CLD_BIN wins over ~/.local/bin" '[ "$out" = "from-env" ]'
rm "$tmp/home/.local/bin/cld" "$tmp/path/cld"
err=$(env -i PATH=/usr/bin:/bin HOME="$tmp/home" sh "$scripts/cld.sh" status 2>&1 >/dev/null); rc=$?
check "missing cld: exit 127 and one line" '[ "$rc" = 127 ] && [ "$(printf "%s\n" "$err" | wc -l | tr -d " ")" = 1 ]'
cp "$here/fake-cld" "$tmp/path/cld"

# 2. arguments and stdin go through untouched.
: > "$FAKE_CLD_LOG"
printf '{"v":1}' | clean "$tmp/path" sh "$scripts/cld.sh" ingest-usage
check "stdin reaches ingest-usage" 'grep -q "^ingest-usage {\"v\":1}$" "$FAKE_CLD_LOG"'
out=$(clean "$tmp/path" sh "$scripts/cld.sh" report --format md); check "report --format md passes its arguments" 'printf "%s" "$out" | grep -q "semaine 34"'
out=$(clean "$tmp/path" sh "$scripts/cld.sh" api dashboard); check "api dashboard prints JSON" 'printf "%s" "$out" | python3 -c "import json,sys; d=json.load(sys.stdin); assert d[\"engine\"][\"meters\"][0][\"key\"]==\"weekly_all\""'

# 3. SessionStart hook: prints the cld JSON, never fails, silent when cld is missing.
out=$(printf '{"session_id":"s","hook_event_name":"SessionStart"}' | clean "$tmp/path" sh "$scripts/session-start.sh"); rc=$?
check "session-start prints the additional context" '[ $rc = 0 ] && printf "%s" "$out" | python3 -c "import json,sys; d=json.load(sys.stdin); assert d[\"hookSpecificOutput\"][\"hookEventName\"]==\"SessionStart\""'
check "session-start forwards the hook stdin" 'grep -q "hook session-start {\"session_id\":\"s\"" "$FAKE_CLD_LOG"'
out=$(printf '{}' | env -i PATH=/usr/bin:/bin HOME="$tmp/empty" sh "$scripts/session-start.sh" 2>&1); rc=$?
check "session-start is silent and exits 0 without cld" '[ $rc = 0 ] && [ -z "$out" ]'
printf '#!/bin/sh\nexit 1\n' > "$tmp/badcld"; chmod +x "$tmp/badcld"
out=$(printf '{}' | env -i PATH=/usr/bin:/bin HOME="$tmp/empty" CLD_BIN="$tmp/badcld" sh "$scripts/session-start.sh" 2>&1); rc=$?
check "session-start exits 0 when cld fails" '[ $rc = 0 ] && [ -z "$out" ]'

# 4. hooks.json command resolves to a script that exists.
cmd=$(python3 -c "import json,sys; print(json.load(open(sys.argv[1]))['hooks']['SessionStart'][0]['hooks'][0]['command'])" "$here/../claude-plugin/hooks/hooks.json")
path=$(printf '%s' "$cmd" | sed 's|^sh "\${CLAUDE_PLUGIN_ROOT}/||; s|"$||')
check "hooks.json points at an existing script ($path)" '[ -f "$here/../claude-plugin/$path" ]'
[ $fail = 0 ] && echo "tous les tests passent" || echo "des tests échouent"
exit $fail
