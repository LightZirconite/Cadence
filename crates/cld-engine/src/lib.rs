//! cld-engine: pure, deterministic forecasting engine for Claude quota meters.
//!
//! No I/O, no clock, no global state: everything comes in through [`EngineInput`] and goes out
//! through [`EngineOutput`]. See `docs/spec/engine.md` for the algorithms; each module states at
//! its top where it departs from the specification and why.
//!
//! Module map: `windows` (resets, segments), `curve` (hourly points, grid windows), `rates`
//! (tokens to points), `regime`, `forecast` (analog ensemble), `pace`, `modes`, `plan`,
//! `backtest` (accuracy, tuning), `grants` (limit resets held by the user), `advice` + `fmt_fr`
//! (texts, French or English per `lang`), `engine` (orchestration).

#[macro_use]
pub mod lang;
pub mod types;

mod advice;
mod backtest;
mod curve;
mod engine;
mod fmt_fr;
mod forecast;
mod grants;
mod modes;
mod pace;
mod plan;
mod rates;
mod regime;
pub mod rng;
pub mod tz;
mod util;
mod windows;

#[cfg(any(test, feature = "synth"))]
pub mod synth;

#[cfg(test)]
mod tests;

pub use types::*;

pub const ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Compute the full dashboard payload for `input`. Never panics; problems go to `warnings`.
pub fn compute(input: &EngineInput) -> EngineOutput {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| engine::run(input))) {
        Ok(out) => out,
        Err(_) => EngineOutput {
            generated_at: input.now,
            engine_version: ENGINE_VERSION.to_string(),
            advice: advice::no_data(),
            warnings: vec![trs!("erreur interne du moteur : résultat vide", "internal engine error: empty result").to_string()],
            ..Default::default()
        },
    }
}

/// Grid-search the forecaster's hyper-parameters on the history contained in `input`.
/// Returns `None` when there is not enough history to tune (fewer than 5 evaluable windows).
pub fn tune(input: &EngineInput) -> Option<Hyper> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| engine::tune(input))).ok().flatten()
}
