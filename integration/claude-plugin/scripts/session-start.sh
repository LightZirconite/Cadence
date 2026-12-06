#!/bin/sh
# Classic SessionStart hook: `cld hook session-start` reads the hook JSON on stdin and prints the
# additional context itself. Never fails and never prints anything else: a missing or broken `cld`
# must not disturb the start of a Claude session.
here=$(dirname "$0")
sh "$here/cld.sh" hook session-start 2>/dev/null
exit 0
