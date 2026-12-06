# CLD-HELP: product and architecture

Display name of the app: **Cadence** (generic name: "Suivi du quota Claude"). Technical id
everywhere else: `cld-help`. UI language: French. Code, comments and docs for developers: English.

## What it is for

One user, one machine (CachyOS, KDE Plasma 6.8 on Wayland, three screens, one of them a small
800x1280 handheld panel). The user pays for the top Claude plan and wants to use the weekly quota
fully without hitting the wall:

1. Where will the week end (per meter), with an honest range.
2. How fast can I go right now: daily budget, and which model and effort level I can afford.
3. Who is burning the quota at this minute (a fleet of agents can eat 30 points in 15 minutes).
4. Is the plan the right one (keep, downgrade, upgrade).
5. Rich statistics, because Claude itself keeps very little.

The more data the app has recorded, the better its forecasts must get.

## Components

```
~/.claude/projects/**.jsonl ─┐                          ┌─ dashboard.json ── cld-help (Qt6/QML app + tray)
Claude Desktop history file ─┤                          │
CLI cache, statusline cache ─┼─► cld daemon ─► SQLite ──┼─ cld api … (JSON) ── app pages, Claude mod
Claude mod (in-app feeder) ──┘        │                 │
                                      └─ cld-engine ────┴─ cld report / status ── /quota, terminal
```

| Path | What | Owner |
|---|---|---|
| `crates/cld-engine` | pure forecasting library (`docs/spec/engine.md`) | engine agent |
| `crates/cld-core` | binary `cld`: storage, ingestion, daemon, JSON API, CLI (`docs/spec/contract.md`) | core agent |
| `app/` | Qt 6 / QML application `cld-help` (`docs/spec/gui.md`) | GUI agent |
| `fixtures/` | example API payloads used by the GUI and by contract tests | GUI agent |
| `integration/`, `packaging/` | Claude plugin (mod), installer, service, desktop entry (`docs/spec/integration.md`) | integration agent |
| `docs/research/` | facts measured on this machine (read the report for your part) | reference |

`crates/cld-engine/src/types.rs` is the authoritative data contract: nobody but the orchestrator
changes field names in it. Additive needs go through a note in the agent's final report.

## Hard rules

- **No credentials, no Anthropic endpoints.** The app never reads the OAuth token files
  (`~/.claude/.credentials.json`, `~/.claude/credentials.json`, tokens inside `~/.claude-switch`,
  cookies) and never calls an Anthropic API. Quota readings come from Claude's own surfaces
  (the mod API inside Claude, files Claude already writes). Anthropic reserves those credentials
  for its own applications.
- **Privacy.** Nothing leaves the machine. The database stores no prompt, no answer, no tool input
  or output: only counts, timings, model names, project paths and session titles. Logs never
  contain file contents, emails or account ids (use a short hash when an id is needed).
- **Never lose data.** Rows are never deleted because a source file vanished or rotated; imports
  are idempotent.
- **Light.** The daemon idles under 25 MB RSS and near 0 % CPU; the app stays under 150 MB RSS,
  stops its timers when hidden, and opens in well under a second.
- **Does not disturb the machine while being built.** During development nothing may be installed,
  enabled or written outside the project directory and the scratch directory: no change under
  `~/.claude`, `~/.config`, `~/.local`, no systemd unit. Use the `CLD_HELP_DATA_DIR`,
  `CLD_HELP_STATE_DIR` and `CLD_HELP_CONFIG_DIR` overrides and read real source files read-only.
  The orchestrator runs the installation at the end.

## Runtime paths (XDG)

| What | Path | Override |
|---|---|---|
| Database (SQLite, WAL) | `~/.local/share/cld-help/cld.db` | `CLD_HELP_DATA_DIR` |
| Dashboard snapshot, logs, spool | `~/.local/state/cld-help/` | `CLD_HELP_STATE_DIR` |
| Configuration | `~/.config/cld-help/config.toml` | `CLD_HELP_CONFIG_DIR` |
| Binaries | `~/.local/bin/cld`, `~/.local/bin/cld-help` | |
| Service | `~/.config/systemd/user/cld-help.service` (`cld daemon`) | |
| Launcher, icon | `~/.local/share/applications/cld-help.desktop`, hicolor `cld-help.svg` | |

## Build and quality bar

- Rust 2021, workspace at the project root. Dependencies stay modest: `rusqlite` (bundled),
  `serde`, `serde_json`, `jiff`, `notify`, `clap`, `anyhow`, `memchr`, `toml`; no async runtime.
  Iterate with debug builds; a clean release build takes several minutes on this machine.
  Each Rust agent uses its own target directory to avoid lock contention:
  `CARGO_TARGET_DIR=<root>/target/<agent>`.
- `cargo test` and `cargo clippy --all-targets -- -D warnings` pass for the crate you own.
- Qt 6.12, C++20, CMake + Ninja, no extra-cmake-modules (not installed). See
  `docs/research/06-toolchain-probes.md` for what was verified on this machine, including the
  only reliable headless screenshot recipe.
- Never make a check pass by weakening it. Report what you could not verify.
- Do not create git commits.
