# Cadence

Cadence tracks your Claude subscription quota on Linux and macOS, and tells you where your week will end.

![Cadence, "Today" screen (demo data)](docs/screenshots/on_track-overview-dark-1280x800.png)

## Install it with your AI agent

Copy this into Claude Code, or any agent that can run commands on your computer:

```text
Install Cadence (https://github.com/LightZirconite/Cadence) on this computer. Read
https://raw.githubusercontent.com/LightZirconite/Cadence/main/INSTALL.md and follow it step
by step: install it, then check that everything works, automatic updates included. Reply to
me in my language.
```

## What it does

- **Forecast**: where each weekly limit (all models, Fable…) will end, with an honest range and the risk of hitting 100 %.
- **Pace**: what you can spend today, and which model and effort level you can afford.
- **Who burns it**: the sessions and agents using your quota right now.
- **Your plan**: whether to keep it, move down or move up.
- **Everywhere you look**: a native app with a tray icon, `/quota` and a status button inside Claude Code, `cld status` in a terminal.
- **Always current**: Cadence updates itself from GitHub releases.

The interface is in English and French: it follows the system language; set `lang = "en"` or `"fr"` in `~/.config/cld-help/config.toml`, or `CADENCE_LANG`, to choose. Everything stays on your machine: Cadence never reads your Claude credentials, never calls Anthropic, and only contacts GitHub to check for updates. It is an independent project, not affiliated with Anthropic. AGPL-3.0 license.

## Install it yourself

```sh
curl -fsSL https://raw.githubusercontent.com/LightZirconite/Cadence/main/install.sh | bash
```

Linux (x86_64) or macOS, no sudo. Full guide, options and uninstall: [INSTALL.md](INSTALL.md).
