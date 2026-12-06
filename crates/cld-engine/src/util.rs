//! Small numeric helpers. Every helper is total: no panic, no NaN out of finite input.

pub(crate) const HOUR: i64 = 3600;
pub(crate) const DAY: i64 = 86_400;

/// Replace a non-finite value by 0.
pub(crate) fn fin(x: f64) -> f64 {
    if x.is_finite() {
        x
    } else {
        0.0
    }
}

/// Round to `d` decimals, finite, without negative zero.
pub(crate) fn rd(x: f64, d: i32) -> f64 {
    let p = 10f64.powi(d);
    fin((x * p).round() / p) + 0.0
}

pub(crate) fn r2(x: f64) -> f64 {
    rd(x, 2)
}

pub(crate) fn r3(x: f64) -> f64 {
    rd(x, 3)
}

/// Guarded division: 0 when the divisor is (nearly) zero or a value is not finite.
pub(crate) fn sdiv(a: f64, b: f64) -> f64 {
    if b.abs() > 1e-12 && a.is_finite() && b.is_finite() {
        a / b
    } else {
        0.0
    }
}

pub(crate) fn clampf(x: f64, lo: f64, hi: f64) -> f64 {
    if x.is_nan() {
        lo
    } else {
        x.max(lo).min(hi)
    }
}

pub(crate) fn sort_f(v: &mut [f64]) {
    v.sort_by(|a, b| a.total_cmp(b));
}

/// Quantile of sorted data with linear interpolation (type 7).
pub(crate) fn quantile_sorted(s: &[f64], q: f64) -> f64 {
    if s.is_empty() {
        return 0.0;
    }
    let pos = clampf(q, 0.0, 1.0) * (s.len() - 1) as f64;
    let i = pos.floor() as usize;
    let f = pos - i as f64;
    if i + 1 < s.len() {
        s[i] * (1.0 - f) + s[i + 1] * f
    } else {
        s[i]
    }
}

/// Same value as [`quantile_sorted`] on the sorted data, by selection (the slice is reordered).
pub(crate) fn quantile_sel(v: &mut [f64], q: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    let pos = clampf(q, 0.0, 1.0) * (v.len() - 1) as f64;
    let i = pos.floor() as usize;
    let f = pos - i as f64;
    let (_, a, rest) = v.select_nth_unstable_by(i, |a, b| a.total_cmp(b));
    let a = *a;
    if rest.is_empty() {
        a
    } else {
        let b = rest.iter().copied().fold(f64::INFINITY, |m, x| if x.total_cmp(&m).is_lt() { x } else { m });
        a * (1.0 - f) + b * f
    }
}

pub(crate) fn quantile(v: &[f64], q: f64) -> f64 {
    let mut s: Vec<f64> = v.iter().copied().filter(|x| x.is_finite()).collect();
    sort_f(&mut s);
    quantile_sorted(&s, q)
}

pub(crate) fn median(v: &[f64]) -> f64 {
    quantile(v, 0.5)
}

pub(crate) fn mean(v: &[f64]) -> f64 {
    if v.is_empty() {
        0.0
    } else {
        fin(v.iter().sum::<f64>() / v.len() as f64)
    }
}

/// Weighted quantile: smallest value whose cumulative weight reaches `q` of the total.
pub(crate) fn wquantile(pairs: &[(f64, f64)], q: f64) -> f64 {
    let mut p: Vec<(f64, f64)> =
        pairs.iter().copied().filter(|(v, w)| v.is_finite() && w.is_finite() && *w > 0.0).collect();
    if p.is_empty() {
        return 0.0;
    }
    p.sort_by(|a, b| a.0.total_cmp(&b.0));
    let tot: f64 = p.iter().map(|x| x.1).sum();
    let target = q * tot;
    let mut c = 0.0;
    for (v, w) in &p {
        c += w;
        if c >= target - 1e-12 {
            return *v;
        }
    }
    p[p.len() - 1].0
}

/// Standard normal CDF (Abramowitz-Stegun 7.1.26 erf, |error| < 1.5e-7).
pub(crate) fn norm_cdf(x: f64) -> f64 {
    if !x.is_finite() {
        return if x > 0.0 { 1.0 } else { 0.0 };
    }
    let z = x.abs() / std::f64::consts::SQRT_2;
    let t = 1.0 / (1.0 + 0.327_591_1 * z);
    let y = 1.0
        - (((((1.061_405_429 * t - 1.453_152_027) * t) + 1.421_413_741) * t - 0.284_496_736) * t
            + 0.254_829_592)
            * t
            * (-z * z).exp();
    if x >= 0.0 {
        0.5 * (1.0 + y)
    } else {
        0.5 * (1.0 - y)
    }
}

/// Seconds of overlap between [a0, a1) and [b0, b1).
pub(crate) fn overlap(a0: i64, a1: i64, b0: i64, b1: i64) -> i64 {
    (a1.min(b1) - a0.max(b0)).max(0)
}
