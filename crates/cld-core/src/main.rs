//! `cld`: collector daemon, JSON API and CLI. See docs/spec/contract.md.

use std::io::Read;

use clap::Parser;
use cld_core::cli::{self, Cli, Cmd, DebugCmd, HookCmd};
use cld_core::paths::{self, Paths};
use cld_engine::{tr, trs};

fn main() {
    let p = Paths::from_env();
    paths::init_log(&p);
    cld_core::config::init_lang(&p);
    // Panics are logged, never printed on stdout (hooks and the API keep their output clean).
    std::panic::set_hook(Box::new(|info| {
        paths::log("PANIC", &info.to_string());
    }));
    let args: Vec<String> = std::env::args().collect();
    let is_api = args.get(1).map(|a| a == "api").unwrap_or(false);
    // Commands run by Claude (hook runner, mod): they must drain stdin and exit 0 whatever happens.
    let is_feeder = args.get(1).map(|a| a == "hook" || a == "ingest-usage").unwrap_or(false);
    let parsed = match Cli::try_parse_from(&args) {
        Ok(c) => c,
        Err(_) if is_feeder => {
            let _ = std::io::copy(&mut std::io::stdin().take(1 << 24), &mut std::io::sink());
            paths::log("WARN", &format!("{}: invalid arguments", args[1]));
            std::process::exit(0);
        }
        Err(e) => {
            if is_api && !matches!(e.kind(), clap::error::ErrorKind::DisplayHelp | clap::error::ErrorKind::DisplayVersion) {
                let msg = e.to_string();
                let first = msg.lines().next().unwrap_or(trs!("arguments invalides", "invalid arguments")).trim_start_matches("error: ");
                std::process::exit(cli::api_error("bad_args", first));
            }
            e.exit();
        }
    };
    let code = match parsed.cmd {
        Cmd::Api { method } => match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| cli::run_api(&p, method))) {
            Ok(Ok(())) => 0,
            Ok(Err(e)) => cli::api_error("failed", &format!("{e:#}")),
            Err(_) => cli::api_error("internal", trs!("erreur interne (voir le journal)", "internal error (see the log)")),
        },
        Cmd::IngestUsage => {
            let _ = std::panic::catch_unwind(|| cli::ingest_usage(&p));
            0
        }
        Cmd::Hook { hook: HookCmd::SessionStart } => {
            let _ = std::panic::catch_unwind(|| cli::hook_session_start(&p));
            0
        }
        other => {
            let r = match other {
                Cmd::Daemon { cycles } => cld_core::daemon::run(&p, cld_core::daemon::DaemonOpts { max_cycles: cycles }),
                Cmd::Status => cli::oneshot(&p).map(|(core, cyc)| println!("{}", cld_core::report::status_from(&core, &cyc, cld_core::util::now()))),
                Cmd::Report { format } => cli::oneshot(&p).map(|(core, cyc)| {
                    println!("{}", cld_core::report::report(&core, &cyc.input, &cyc.dashboard, cld_core::util::now(), format == "md"))
                }),
                Cmd::Statusline => cli::statusline(&p),
                Cmd::Doctor => cli::doctor(&p).map(|d| println!("{}", cld_core::report::doctor_text(&d))),
                Cmd::Refresh => cli::refresh(&p),
                Cmd::Import { source } => cli::import(&p, &source),
                Cmd::Recost => cli::recost(&p),
                Cmd::Backtest => cli::backtest(&p),
                Cmd::Debug { what: DebugCmd::EngineInput } => cli::debug_engine_input(&p),
                Cmd::Export { format, out } => cli::export(&p, &format, &out),
                Cmd::OpenApp => cli::open_app(),
                Cmd::VerifyRelease { file, signature, version } => cld_core::update::verify_release(&file, &signature, &version).map(|()| {
                    println!("signature ok (cadence v{version})");
                }),
                Cmd::Update { check, enable_auto, disable_auto } => cld_core::update::run(check, enable_auto, disable_auto).map(|code| {
                    if code != 0 {
                        std::process::exit(code);
                    }
                }),
                Cmd::Api { .. } | Cmd::IngestUsage | Cmd::Hook { .. } => Ok(()),
            };
            match r {
                Ok(()) => 0,
                Err(e) => {
                    eprintln!("{}", tr!("cld : {e:#}", "cld: {e:#}"));
                    1
                }
            }
        }
    };
    std::process::exit(code);
}
