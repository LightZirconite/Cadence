//! Synthetic backtest and timings:
//! `cargo run -p cld-engine --release --features synth --example synth_backtest [seeds]`.
//! Generates 30 complete weeks (two regimes, 30 % non-local, gaps, integer samples) per seed,
//! prints the accuracy table, the tuned hyper-parameters and the compute / tune times.

use std::time::Instant;

use cld_engine::synth::{generate, SynthConfig};
use cld_engine::{compute, tune};

fn main() {
    let seeds: u64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(3);
    let (mut tc, mut tt) = (Vec::new(), Vec::new());
    for seed in 1..=seeds {
        for fill in [0.0, 0.6] {
            let cfg = SynthConfig { seed, weeks: 30, current_h: 80.0, fill_up_prob: fill, ..Default::default() };
            let (mut input, _truth) = generate(&cfg);
            let t0 = Instant::now();
            let out = compute(&input);
            let cold = t0.elapsed().as_secs_f64() * 1e3;
            let t0 = Instant::now();
            let again = compute(&input);
            tc.push(t0.elapsed().as_secs_f64() * 1e3);
            if tc.len() == 1 {
                println!("first compute call (includes the one-time tz database load): {cold:.1} ms");
            }
            assert_eq!(out, again, "compute must be deterministic");
            println!("seed {seed}, fill-up probability {fill}: {} windows, method {}", out.windows.len(), out.meters[0].forecast.method);
            let a = &out.accuracy;
            println!("  offset_h    n    mae   bias  cover80  mae_linear  mae_typical   (defaults)");
            for r in &a.rows {
                println!(
                    "  {:>8} {:>4} {:>6.2} {:>6.2} {:>8.3} {:>11.2} {:>12.2}",
                    r.offset_h, r.n, r.mae, r.bias, r.coverage_80, r.mae_linear, r.mae_typical
                );
            }
            let t1 = Instant::now();
            let h = tune(&input);
            tt.push(t1.elapsed().as_secs_f64() * 1e3);
            println!("  tuned: {h:?}");
            if let Some(h) = h {
                input.config.tuned = Some(h);
                let o2 = compute(&input);
                let cov: f64 = o2.accuracy.rows.iter().map(|r| r.coverage_80 * r.n as f64).sum::<f64>()
                    / o2.accuracy.rows.iter().map(|r| r.n as f64).sum::<f64>().max(1.0);
                let m72 = o2.accuracy.rows.iter().find(|r| r.offset_h == 72);
                println!(
                    "  with tuned: coverage(all offsets) {:.3}, mae72 {:?}, mae_linear72 {:?}",
                    cov,
                    m72.map(|r| r.mae),
                    m72.map(|r| r.mae_linear)
                );
            }
        }
    }
    let mx = |v: &[f64]| v.iter().copied().fold(0.0, f64::max);
    println!("timing (26-window history): compute max {:.1} ms, tune max {:.1} ms", mx(&tc), mx(&tt));
}
