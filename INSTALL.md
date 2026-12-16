# Installing Cadence: guide for AI agents (and humans)

You are an agent installing Cadence for a user. This file has everything you need. Rules:

- **Talk to the user in their language.** This file is in English; your messages should not be,
  unless the user writes in English.
- Run the commands yourself, in order. Show the user what you run when it changes their system.
- **Never claim a result you did not see.** If a step fails, say which one, quote the error, and
  use the troubleshooting section before trying anything else.
- **Ask before** using `sudo`, changing a default option, or touching anything outside what is
  listed here. Cadence itself installs without `sudo`.
- At the end, give the user the short report described in step 5.

## 1. What Cadence is

Cadence tracks the user's Claude subscription quota (the weekly limits shown in Claude's usage
settings) and forecasts where each week will end. Repository:
<https://github.com/LightZirconite/Cadence> (AGPL-3.0 license, independent project, not affiliated with
Anthropic). Its interface is in French.

It has four parts, all installed for the current user only:

| Part | What it does |
|---|---|
| `cld` | the collector and command line: reads Claude's local files, stores counters in SQLite, computes the forecast |
| background service | `cld daemon`: a systemd user service on Linux, a LaunchAgent on macOS |
| `cld-help` | the desktop app "Cadence" (Qt 6) with a tray / menu bar icon |
| Claude Code plugin | `/quota`, a status button under the prompt, one line of quota context at session start |

Privacy: Cadence stores only counters and dates (tokens per request, model, effort, duration,
project path, session title, and the quota percentages Claude itself shows). It never stores
prompts, answers or tool input/output, never reads Claude's credential files, never calls
Anthropic, and sends nothing off the machine. Its only network access is the daily update check
against GitHub (section 7).

## 2. Check the machine first

Run these and keep the answers; do not assume.

```sh
uname -s -m                                   # system and architecture
command -v curl tar bash                      # all three are needed
command -v claude && claude --version         # Claude Code, for the plugin (optional)
command -v cld cld-help                       # is Cadence already installed?
ls -d ~/.local/share/cld-help ~/.config/cld-help ~/.local/state/cld-help 2>/dev/null
cat ~/.config/cld-help/install.conf 2>/dev/null   # how it was installed, if it was
```

On Linux, also:

```sh
systemctl --user is-system-running            # the systemd user session (service, updates)
echo "$XDG_SESSION_TYPE"                      # wayland or x11
```

What the answers mean:

- **Linux x86_64** or **macOS** (Apple silicon or Intel, macOS 14.4 or later): the installer
  downloads a prebuilt release. Qt is included; nothing else to install.
- **Anything else** (Linux on ARM, for example): Cadence must be built from source (section 9).
  Tell the user and ask before going on.
- **No `claude` command**: the plugin cannot be installed. Ask the user whether to install
  without it (`--no-plugin`) or to install Claude Code first.
- **`systemctl --user` does not work** (no systemd, a container, WSL without systemd): there is no
  background service and no automatic update. Ask the user, then use `--no-service`.
- **Already installed**, in any way (an earlier release, a build from a clone, a copy by hand):
  if any command or directory above exists, go to step 2b first. Cadence is always installed
  fresh, through the official installer.

## 2b. Remove any previous installation completely

Only when step 2 found something. Tell the user in one sentence that the existing Cadence,
its data included, is deleted and reinstalled cleanly, then do it:

```sh
pkill -x cld-help 2>/dev/null || true                  # quit the app if it runs
if [ -x ~/.local/share/cld-help/uninstall.sh ]; then
  ~/.local/share/cld-help/uninstall.sh --purge --yes
else                                                    # older installs: the repository's uninstaller
  curl -fsSL https://raw.githubusercontent.com/LightZirconite/Cadence/main/packaging/uninstall.sh | bash -s -- --purge --yes
fi
rm -rf ~/.local/share/cld-help ~/.local/state/cld-help ~/.config/cld-help   # what the uninstaller keeps (archive/)
```

On macOS, also remove a copy dragged into `/Applications`: `rm -rf /Applications/Cadence.app`
(only if it exists). Never delete a clone of the repository: those are the user's own files;
only the installation goes.

Check that nothing is left; every command must print nothing:

```sh
command -v cld cld-help
ls -d ~/.local/share/cld-help ~/.local/state/cld-help ~/.config/cld-help 2>/dev/null
claude plugin list 2>/dev/null | grep cld-help
```

- Linux: `systemctl --user list-unit-files 'cld-help*' --no-legend` prints nothing.
- macOS: `ls ~/Library/LaunchAgents | grep cld-help` and `ls -d ~/Applications/Cadence.app 2>/dev/null`
  print nothing.

If something is left, remove it (`systemctl --user disable --now <unit>` then delete its file;
`launchctl bootout gui/$(id -u)/<label>` then delete the plist; `claude plugin uninstall
cld-help@cadence --scope user` and `claude plugin marketplace remove cadence`), check again, then
go on to step 3.

## 3. Install

```sh
curl -fsSL https://raw.githubusercontent.com/LightZirconite/Cadence/main/install.sh | bash
```

To pass options: `curl -fsSL …/install.sh | bash -s -- --no-plugin`. Use the defaults unless the
user wants otherwise or step 2 said so.

| Option | Effect |
|---|---|
| `--no-plugin` | no Claude Code plugin |
| `--no-service` | no background service and no automatic update |
| `--no-autostart` | the tray icon does not start at login |
| `--no-auto-update` | no daily update check (`cld update` still works) |
| `--version X.Y.Z` | a given release instead of the latest (the daily update then moves to the latest: add `--no-auto-update` to stay) |
| `--from-source` | build from source instead of downloading (section 9) |
| `--dry-run` | print what would be done, change nothing |

What the installer does: finds the latest release on GitHub, downloads the archive for this
system with its `SHA256SUMS` and the signature `SHA256SUMS.minisig`, checks the signature (when
`minisign` is installed; otherwise it says so and relies on HTTPS) and the checksum, then installs
(no `sudo`, everything under the home directory):

| What | Linux | macOS |
|---|---|---|
| commands | `~/.local/bin/cld`, `~/.local/bin/cld-help` | same |
| app | `~/.local/share/cld-help/app/<version>/` (with its Qt) | `~/Applications/Cadence.app` |
| launcher | `~/.local/share/applications/cld-help.desktop` | Launchpad, Spotlight |
| service | `~/.config/systemd/user/cld-help.service` | `~/Library/LaunchAgents/io.github.lightzirconite.cld-help.plist` |
| tray at login | `~/.config/autostart/cld-help.desktop` | `~/Library/LaunchAgents/io.github.lightzirconite.cld-help.tray.plist` (from the next login) |
| daily update | `~/.config/systemd/user/cld-help-update.timer` (+ `.service`) | `~/Library/LaunchAgents/io.github.lightzirconite.cld-help.update.plist` |
| updater, uninstaller | `~/.local/share/cld-help/update.sh`, `~/.local/share/cld-help/uninstall.sh` | same |
| install record | `~/.config/cld-help/install.conf` | same |
| Claude plugin | `~/.local/share/cld-help/claude` (marketplace `cadence`, plugin `cld-help@cadence`) | same |

It then imports the existing Claude history and runs a first computation. It ends with
"Cadence X.Y.Z is installed." If it warns that `~/.local/bin` is not in the `PATH`, tell the user
and offer to add it to their shell profile.

## 4. Verify: every item must pass

Use the full path `~/.local/bin/cld` if `cld` is not found in this shell.

1. **The command works**: `cld --version` prints `cld X.Y.Z`, the version the installer named.
2. **Diagnostics**: `cld doctor`. Its output is in French; translate the lines for the user. Each
   line is `[ok]` or `[!!]` with a fix (`→`). Right after a first install these `[!!]` lines are
   normal and go away on their own: *Historique Claude Desktop*, *Module Claude*, *Compte*,
   *Fraîcheur des relevés* (no quota reading yet: they fill in once Claude Desktop runs or a
   Claude Code session opens with the plugin). *Transcriptions Claude Code* is `[!!]` only if
   Claude Code was never used on this machine. These must be `[ok]`:
   - *Base de données* (database),
   - *Collecteur* (the service), unless `--no-service`,
   - *Mises à jour automatiques*: `actives · version X.Y.Z · dernière vérification …`, unless
     `--no-service` or `--no-auto-update` (then it says `désactivées`, which is expected).
3. **The service runs** (skip with `--no-service`):
   - Linux: `systemctl --user is-active cld-help.service` prints `active`.
   - macOS: `launchctl print gui/$(id -u)/io.github.lightzirconite.cld-help | grep state`
     shows `state = running`.
4. **Automatic updates work** (skip with `--no-service` or `--no-auto-update`):
   - `cld update --check` reaches GitHub and prints the installed version, the latest release,
     `Automatic updates:  on (checked once a day)` and `Up to date.`
   - Linux: `systemctl --user list-timers cld-help-update.timer` shows the timer with a next run.
     Run the job once, the way the timer does:
     `systemctl --user start cld-help-update.service && systemctl --user status cld-help-update.service --no-pager`
     must end in `status=0/SUCCESS` (just after the install it only notes that it checked
     recently; that is a success).
   - macOS: `launchctl print gui/$(id -u)/io.github.lightzirconite.cld-help.update` shows the
     agent with `last exit code = 0`, and `~/.local/state/cld-help/update.log` has no error.
   - `cat ~/.local/state/cld-help/update.state` shows `result=installed` (or `current`) and a
     recent `last_check` (Unix time).
5. **The app starts**: `cld-help --version` prints `cld-help X.Y.Z` (it needs the graphical
   session). Then the user can open "Cadence" from the application menu, or run `cld-help`.
   On Linux under X11, an error about the `xcb` platform plugin means a system library is
   missing: `libxcb-cursor0` (Debian, Ubuntu) or `xcb-util-cursor` (Fedora, Arch). Ask before
   installing it with `sudo`.
6. **The plugin** (skip with `--no-plugin`): `claude plugin list` shows `cld-help@cadence`.
   Tell the user to type `/reload-plugins` in their open Claude Code sessions (or restart them),
   then `/quota`.

## 5. Report to the user

In their language, briefly:

- the version installed and what was installed (app, service, plugin, automatic updates);
- the result of each check in step 4, with anything that failed and what you did about it;
- that the first quota reading appears once Claude Desktop is open or a Claude Code session
  starts with the plugin, and that the forecast gets sharper with a few days of history;
- how to use it: open "Cadence" (or `cld-help`), `cld status` in a terminal, `/quota` in Claude;
- that Cadence updates itself once a day, and how to uninstall it (section 8).

## 6. Everyday use

| Command | Effect |
|---|---|
| `cld-help` | opens the app (`--tray`: start in the tray / menu bar) |
| `cld status` | three lines: where the week is and where it is heading |
| `cld report` | the full report (what `/quota` shows) |
| `cld statusline` | one line, e.g. `sem 34 % → 91 % · Fable 61 % · reset 6 j 23 h` |
| `cld doctor` | diagnostics |
| `cld refresh` | recompute now |
| `cld update` | install the latest release now (`--check`: only compare versions) |
| `/quota` in Claude Code | the report, without calling the model |

By default Cadence counts Claude Desktop only (`scope_entrypoints = ["claude-desktop"]` in
`~/.config/cld-help/config.toml`; an empty list counts every surface: terminal, IDEs, SDK). The
plan is set with `plan = "ultra"` (or `max`, `pro`) in the same file. Holidays and busy weeks,
reset grants offered by Claude, and every other setting are in the app's settings, and in
`cld api --help`.

## 7. Updates

- **Automatic**: once a day (systemd timer on Linux, launchd agent on macOS), the installed
  updater `~/.local/share/cld-help/update.sh --update --auto` asks GitHub for the latest release.
  When it is newer, it downloads it, checks its signature with the installed `cld` (an unsigned
  release, a bad signature or the signature of another release is refused), checks its SHA256
  checksum and reinstalls with the same options, keeping the data. If the new `cld` does not
  start, the previous one is put back. The service restarts on the new version; the user gets a
  desktop notification. A check that ran less than 12 hours ago is skipped.
- **By hand**: `cld update` (or rerun the install command). `cld update --check` only compares.
- **Turn off / on**: `cld update --disable-auto`, `cld update --enable-auto`.
- **Status**: the *Mises à jour automatiques* line of `cld doctor` (also in the app's settings),
  and `~/.local/state/cld-help/update.state`.
- **Logs**: Linux `journalctl --user -u cld-help-update -n 50`; macOS
  `~/.local/state/cld-help/update.log`.
- An installation built from a clone of the repository (`CHANNEL=dev` in `install.conf`) never
  updates itself: update it with `git pull`, then `packaging/install.sh`.

## 7b. Verify a release by hand

Every release since 0.1.1 has `SHA256SUMS` signed with [minisign](https://jedisct1.github.io/minisign/).
The public key is:

```text
RWTb/wYg7YdntEmGjzpfLk0ofpj3nDlQFGYFVI/5xqCuXT+MsTj0PvzO
```

Download the archive, `SHA256SUMS` and `SHA256SUMS.minisig` of a release, then:

```sh
minisign -V -P RWTb/wYg7YdntEmGjzpfLk0ofpj3nDlQFGYFVI/5xqCuXT+MsTj0PvzO -m SHA256SUMS
sha256sum -c --ignore-missing SHA256SUMS      # macOS: shasum -a 256 -c --ignore-missing SHA256SUMS
```

The first command must print `Trusted comment: cadence vX.Y.Z` for the release you downloaded.

## 8. Uninstall

```sh
~/.local/share/cld-help/uninstall.sh --dry-run     # what would be removed
~/.local/share/cld-help/uninstall.sh               # keeps the database, settings and state
~/.local/share/cld-help/uninstall.sh --purge       # also deletes the data (asks; --yes to skip)
```

It removes the service, the update timer or agent, the app, the commands, the launcher and the
plugin (`--no-plugin` leaves the plugin alone).

## 9. Build from source

For systems without a prebuilt release, or with `--from-source`: the installer clones the
release tag into `~/.local/share/cld-help/src` and builds it (and rebuilds it at each update).
Needed first: `git`, Rust (<https://rustup.rs>), CMake 3.24+, Ninja, Qt 6.8+ with the
Qt Declarative (Quick, QuickControls2, QuickShapes) and Qt Tools (translations) modules, and a C++20 compiler.

| System | Packages |
|---|---|
| Debian 13+, Ubuntu 25.04+ | `sudo apt install build-essential cmake ninja-build qt6-base-dev qt6-declarative-dev qt6-tools-dev qt6-l10n-tools libxkbcommon-dev` |
| Fedora 41+ | `sudo dnf install gcc-c++ cmake ninja-build qt6-qtbase-devel qt6-qtdeclarative-devel qt6-qttools-devel qt6-linguist libxkbcommon-devel` |
| Arch | `sudo pacman -S --needed base-devel cmake ninja qt6-base qt6-declarative qt6-tools` |
| macOS | `brew install qtbase qtdeclarative qttools cmake ninja` |

Check that the distribution's Qt is 6.8 or later (`qmake6 -query QT_VERSION`); older ones cannot
build Cadence. Ask the user before installing packages with `sudo`.

Developers work from a clone instead: `git clone https://github.com/LightZirconite/Cadence.git`,
then `packaging/install.sh` (`--dry-run` first). That install records `CHANNEL=dev` and does not
update itself. Tests: `cargo test --workspace`; the CI workflows are in `.github/workflows/`.

## 10. Troubleshooting

| Symptom | What to do |
|---|---|
| `could not find the latest release` | no network, or GitHub unreachable: retry; `curl -I https://github.com` |
| `checksum mismatch` | the download was corrupted or tampered with: retry; never bypass the check |
| `cld: command not found` | `~/.local/bin` is not in the `PATH`: use the full path, or add it to the shell profile |
| *Collecteur : arrêté* | Linux: `systemctl --user status cld-help` and `journalctl --user -u cld-help -n 50`; macOS: `launchctl print gui/$(id -u)/io.github.lightzirconite.cld-help` and `~/.local/state/cld-help/launchd.err.log` |
| *Mises à jour automatiques* `[!!]` | run `cld update` to see the error, then read the update log (section 7) |
| no quota reading after a while | open Claude Desktop (it writes its usage history every 15 minutes) or a Claude Code session with the plugin |
| `/quota` or the button missing in Claude | `claude plugin list` must show `cld-help@cadence`, then `/reload-plugins`; plugin UI features are experimental in Claude Code |
| app does not start on Linux X11 | install `libxcb-cursor0` / `xcb-util-cursor` (step 4.5) |
| Linux: `libEGL.so.1` or `libOpenGL.so.0` not found | the OpenGL libraries a desktop normally has: `libegl1 libopengl0` (Debian, Ubuntu), `libglvnd-egl libglvnd-opengl` (Fedora), `libglvnd` (Arch) |
| macOS: "Cadence is damaged" or "unidentified developer" | `xattr -dr com.apple.quarantine ~/Applications/Cadence.app` (the app is not notarized; the installer already does this) |
| macOS: no notifications | allow notifications for "Script Editor" in System Settings > Notifications |

## 11. Where the data is

| What | Where |
|---|---|
| database | `~/.local/share/cld-help/cld.db` |
| logs, dashboard snapshot, update state | `~/.local/state/cld-help/` |
| settings | `~/.config/cld-help/config.toml` |

`CLD_HELP_DATA_DIR`, `CLD_HELP_STATE_DIR` and `CLD_HELP_CONFIG_DIR` move these directories.
