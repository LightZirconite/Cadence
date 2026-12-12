# Integration and packaging specification (`integration/`, `packaging/`, `README.md`)

Read `docs/SPEC.md` first, then `docs/research/04-claude-integration.md` (the mod contract, with a
validated example under the scratch directory it names: reuse it), `docs/research/01-old-forecast.md`
(the old tool and its removal manifest, section 7) and `docs/spec/contract.md` sections 2, 7 and 9
(the `cld` commands you call).

Nothing in this part may be installed during development: no `claude plugin install`, no write
under `~/.claude`, `~/.config` or `~/.local`, no `systemctl enable`. Validate statically
(`claude plugin validate`, `tsc` against the mod typings, `bash -n`, `shellcheck` if present,
`desktop-file-validate`, `systemd-analyze verify`) and with a fake `cld` on a temporary `PATH`.

## 1. Claude plugin `cld-help` (`integration/claude-plugin/`)

A mod: a plugin whose `hooks/hooks.json` lists a TypeScript module, plus one classic hook.

- **Feeder.** On `session.start`, on every `turn.complete`, on `session.measure` when a
  rate-limit window moved, and every 5 minutes while a session is open: read `$.session.usage()`;
  when the host exposes labelled windows through `$.mcp.call` (server `ccd_session_mgmt`, tool
  `get_usage`), add them: this is the only way the Fable-scoped meter is obtained. The host tool
  is usually not connected yet when the session starts, so a failed probe is retried with a
  growing delay (30 s, 2 min, 5 min, then every 15 min), never given up for the session (the
  first version gave up after one failure and the Fable meter went unread for three weeks) and
  never in a tight loop. The push carries `windows_probe` / `windows_error` for `cld doctor`, and
  `idle: true` when no response of the session has just arrived (timer tick, session start): its
  `rate_limits` are then a cached value. Push one JSON object to `cld ingest-usage` on stdin
  (`docs/spec/contract.md` section 2). Skip the push when nothing changed since the last one.
  All failures are silent.
- **`/quota`** (`$.command.register`): prints `cld report --format md`. No model call.
- **Prompt hint button**: a compact reading such as `▂▅▇ 34 % → 91 %` (from `cld statusline` or
  the dashboard file), with a warning glyph when the advice tone is `danger`. Pressing it opens
  the pane. It takes the place the old forecast mod used; leave the band above the prompt to the
  token-optimizer plugin.
- **Pane "Cadence"**: both meters with their projection, the advice (title, body, actions), the
  three most capable affordable modes, the top live sessions, a small week chart where the surface
  supports `Svg`, and two buttons: "Ouvrir Cadence" (`cld open-app`) and "Rafraîchir"
  (`cld refresh`). Refresh every 60 s while open; degrade to text on the terminal surface.
- **Classic hook `SessionStart`**: runs `cld hook session-start` (it prints the additional context
  itself; section 9 of the contract). This is what makes every Claude session quota-aware.
- `cld` is resolved as `~/.local/bin/cld` first, then `cld` on `PATH`; when it is missing the
  plugin shows one line explaining how to install and stays quiet afterwards.
- Works in the Desktop Code tab and in the terminal CLI; state what could only be validated
  statically.

Provide a folder marketplace so that `claude plugin marketplace add <dir>` followed by
`claude plugin install cld-help@<marketplace> --scope user` works from the installed location
`~/.local/share/cld-help/claude` (the installer copies it there).

## 2. Packaging (`packaging/`)

- `install.sh` (idempotent, `set -euo pipefail`, French messages, `--dry-run` prints every action
  without doing it): build release binaries (`cargo build --release -p cld-core`, CMake for the
  app), install `cld` and `cld-help` to `~/.local/bin`, the desktop entry and the icons, the
  systemd user service (`enable --now`), the autostart entry for `cld-help --tray`, the Claude
  plugin (marketplace add + install), then run `cld import claude-switch` and `cld refresh`.
  Switches: `--no-plugin`, `--no-service`, `--no-autostart`, `--skip-build`.
- `uninstall.sh`: the reverse, keeping the database unless `--purge`.
- `cld-help.service`: `ExecStart=%h/.local/bin/cld daemon`, `Restart=on-failure`, low priority
  (`Nice=10`, `IOSchedulingClass=idle`), `MemoryHigh=96M`, sandboxing that still lets it read
  `~/.claude` and `~/.config/Claude` and write its own directories.
- `cld-help.desktop` (Name=Cadence, GenericName=Suivi du quota Claude, French and English
  keywords, StartupWMClass matching the app), icons: an original, simple mark (a gauge arc),
  `cld-help.svg` in colour and `cld-help-symbolic.svg`, legible at 16 px.
- `remove-old-forecast.sh`: removes the old `forecast` tool following section 7 of research
  report 01. Dry run by default; with `--apply` it first archives every file it will touch into
  `~/.local/share/cld-help/archive/old-forecast-<date>.tar.gz`, prefers the official commands
  (`claude plugin uninstall forecast@local-mods`, `claude plugin marketplace remove local-mods`),
  then removes the listed leftovers and the two Codex configuration tables, backing up each edited
  configuration file next to it. It must touch nothing outside that manifest and must keep
  `~/.local/bin/__pycache__` (other tools use it).

## 3. README.md, INSTALL.md (project root, English)

- `README.md`, very short: the screenshot, a prompt to paste into an AI agent (it points to
  `INSTALL.md` and asks the agent to answer in the user's language), what Cadence does, the
  privacy line, and the one-line installer last.
- `INSTALL.md`, written for agents: checks before installing, the install command and its
  options, what goes where, a verification list (service, `cld doctor`, automatic updates, app,
  plugin), the report to give the user, usage, updates, uninstall, build from source,
  troubleshooting, data locations.

## 4. Releases and updates

- `install.sh` (root): installs the latest GitHub release for the current user (prebuilt for
  Linux x86_64 and macOS, from source elsewhere or with `--from-source`), verifying the archive
  against `SHA256SUMS`, then runs the archive's `packaging/install.sh --prebuilt`. Installed as
  `~/.local/share/cld-help/update.sh`, it also does the updates (`--update`, `--check`, `--auto`).
- `packaging/install.sh` records the installation in `~/.config/cld-help/install.conf`
  (`CHANNEL` release, source or dev, version, options) and, except for a working copy (dev),
  schedules the daily check: `cld-help-update.timer` (systemd) or the
  `io.github.lightzirconite.cld-help.update` LaunchAgent. The check writes
  `~/.local/state/cld-help/update.state`, which `cld doctor` reports ("Mises à jour
  automatiques"). `cld update` runs it by hand.
- `packaging/bundle.sh` makes the archives (`cadence-<version>-linux-x86_64.tar.gz`, with Qt
  next to the app; `cadence-<version>-macos-universal.tar.gz`, macdeployqt and an ad hoc
  signature). `.github/workflows/build.yml` builds and tests them for CI and for
  `release.yml`, which publishes them on a `v*` tag; `tools/test-release.sh` is the end-to-end
  test (install, scheduled update, bad checksum, uninstall).

## Acceptance

Every script passes its static checks and its `--dry-run`; the plugin validates; the report lists
exactly what was verified and what can only be confirmed once installed.
