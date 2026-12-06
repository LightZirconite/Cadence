#!/bin/sh
# Type-checks the plugin (hooks, types, tests) against the mod typings written by Claude Code.
# The typings are not part of this repository: they are found in a Claude plugin-authoring skill
# folder (re-created by any session) or given with CLD_CC_TYPES=/path/to/claude-code.d.ts.
# Usage: typecheck.sh [scratch-dir]      (default scratch: a fresh mktemp -d, removed afterwards)
set -eu
here=$(cd "$(dirname "$0")" && pwd)
plugin=$(cd "$here/../claude-plugin" && pwd)
types="${CLD_CC_TYPES:-}"
if [ -z "$types" ]; then
  types=$(ls -t /tmp/claude-*/bundled-skills/*/*/plugin-authoring/types/claude-code.d.ts 2>/dev/null | head -n 1 || true)
fi
if [ -z "$types" ] || [ ! -f "$types" ]; then
  echo "typings introuvables: définissez CLD_CC_TYPES=/chemin/claude-code.d.ts" >&2
  exit 2
fi
tmp="${1:-$(mktemp -d)}"
mkdir -p "$tmp/types/claude-code"
cp "$types" "$tmp/types/claude-code/index.d.ts"
cat > "$tmp/tsconfig.json" <<JSON
{"compilerOptions":{"target":"es2023","lib":["es2023"],"module":"esnext","moduleResolution":"bundler","strict":true,
"noUncheckedIndexedAccess":true,"noEmit":true,"skipLibCheck":true,"jsx":"react","jsxFactory":"h","jsxFragmentFactory":"Fragment",
"typeRoots":["$tmp/types"],"types":["claude-code"]},
"include":["$plugin/hooks","$plugin/types","$plugin/tests"]}
JSON
tsc -p "$tmp/tsconfig.json"
echo "tsc: aucune erreur"
