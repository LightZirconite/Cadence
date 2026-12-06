//! Accuracy table for an `EngineInput` dump:
//! `cargo run -p cld-engine --release --example backtest -- input.json`.
//! Also prints the primary meter's windows, the live forecast, the advice, the hyper-parameters
//! `tune()` would choose with the accuracy they give, and the measured compute / tune times.

use std::time::Instant;

use cld_engine::{compute, tune, EngineInput, EngineOutput};

fn utc(ts: i64) -> String {
    let l = cld_engine::tz::civil(ts);
    format!("{:04}-{:02}-{:02} {:02}:{:02}Z", l.year, l.month, l.mday, l.hour, l.minute)
}

pub fn print_accuracy(out: &EngineOutput) {
    let a = &out.accuracy;
    println!("accuracy: {} evaluated window(s); skill_vs_linear(72h) = {:?}", a.evaluated_windows, a.skill_vs_linear);
    println!("  offset_h    n    mae   bias  cover80  mae_linear  mae_typical");
    for r in &a.rows {
        println!(
            "  {:>8} {:>4} {:>6.2} {:>6.2} {:>8.3} {:>11.2} {:>12.2}",
            r.offset_h, r.n, r.mae, r.bias, r.coverage_80, r.mae_linear, r.mae_typical
        );
    }
    println!("  note: {}", a.note);
}

fn main() {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: backtest <engine-input.json>");
        std::process::exit(2);
    };
    let s = match std::fs::read_to_string(&path) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("cannot read {path}: {e}");
            std::process::exit(2);
        }
    };
    let mut input: EngineInput = match serde_json::from_str(&s) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("invalid EngineInput JSON: {e}");
            std::process::exit(2);
        }
    };
    let t0 = Instant::now();
    let out = compute(&input);
    let t_compute = t0.elapsed();
    println!("windows of the primary meter (newest first):");
    println!("  start              final   peak  obs   capped extra regime   day_share  nl_pts");
    for w in &out.windows {
        println!(
            "  {} {:>6.1} {:>6.1} {:>5.2} {:>6} {:>5} {:<8} {:>8.3} {:>7.1}{}",
            utc(w.start),
            w.final_pct,
            w.peak_pct,
            w.observed_frac,
            w.capped,
            w.extra_resets,
            w.regime,
            w.day_share,
            w.non_local_pts,
            if w.complete { "" } else { "  (current)" }
        );
    }
    for m in &out.meters {
        let f = &m.forecast;
        println!(
            "meter {}: U={} (est {}), D={}, elapsed {:.3}, stale={}, method={}, p10/p50/p90 = {}/{}/{}, p_hit={}, hit_p50={:?}, n_analogs={}, n_eff={}, confidence={}, exp_err={:?}",
            m.key, m.used_pct, m.used_pct_est, m.demand_so_far, m.elapsed_frac, m.stale, f.method, f.p10, f.p50, f.p90,
            f.p_hit, f.hit_ts_p50.map(utc), f.n_analogs, f.n_eff, f.confidence, f.expected_abs_error
        );
        let p = &m.pace;
        println!(
            "  pace: ideal_now={} delta={} status={} today_budget={} today_spent={} throttle={:?}; burn 15m={} 60m={} today={} 24h={}",
            p.ideal_now_pct, p.delta_pts, p.status, p.today_budget_pts, p.today_spent_pts, p.throttle,
            m.burn.pts_per_h_15m, m.burn.pts_per_h_60m, m.burn.pts_today, m.burn.pts_last_24h
        );
    }
    println!("regime: {} ({}), p_busy={}", out.regime.current, out.regime.basis, out.regime.p_busy);
    println!("advice [{}|{}]: {} / {} / {:?}", out.advice.tone, out.advice.code, out.advice.title, out.advice.body, out.advice.actions);
    println!("plan [{}]: {} / {}", out.plan.verdict, out.plan.title, out.plan.body);
    for r in &out.rates {
        println!("rates {}: stage={} pooled={:?} blocks={} non_local_share={}", r.meter, r.stage, r.pooled_pts_per_usd, r.blocks, r.non_local_share);
    }
    for w in &out.warnings {
        println!("warning: {w}");
    }
    print_accuracy(&out);
    let t1 = Instant::now();
    let tuned = tune(&input);
    let t_tune = t1.elapsed();
    println!("tune(): {tuned:?}");
    if let Some(h) = tuned {
        input.config.tuned = Some(h);
        let out2 = compute(&input);
        println!("with tuned hyper-parameters:");
        print_accuracy(&out2);
    }
    println!("timing: compute {:.1} ms, tune {:.1} ms", t_compute.as_secs_f64() * 1e3, t_tune.as_secs_f64() * 1e3);
}
