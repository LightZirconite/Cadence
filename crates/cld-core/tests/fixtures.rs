//! Every `fixtures/**/*.json` of the project deserialises into the matching API type and
//! serialises back with the same set of keys. Files are matched by their stem
//! (`dashboard.json`, `breakdown.json`, ...); unknown stems are reported and skipped.
//! Passes trivially when `fixtures/` does not exist yet.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use cld_core::model::*;
use serde_json::Value;

fn keys(v: &Value, prefix: &str, out: &mut BTreeSet<String>) {
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                let p = format!("{prefix}.{k}");
                out.insert(p.clone());
                keys(x, &p, out);
            }
        }
        Value::Array(a) => {
            for x in a {
                keys(x, &format!("{prefix}[]"), out);
            }
        }
        _ => {}
    }
}

fn roundtrip<T: serde::de::DeserializeOwned + serde::Serialize>(path: &Path, v: &Value) -> Result<(), String> {
    let t: T = serde_json::from_value(v.clone()).map_err(|e| format!("{}: does not deserialise: {e}", path.display()))?;
    let back = serde_json::to_value(&t).map_err(|e| e.to_string())?;
    let (mut a, mut b) = (BTreeSet::new(), BTreeSet::new());
    keys(v, "", &mut a);
    keys(&back, "", &mut b);
    if a != b {
        let missing: Vec<_> = b.difference(&a).take(15).collect();
        let unknown: Vec<_> = a.difference(&b).take(15).collect();
        return Err(format!("{}: key sets differ; absent from fixture: {missing:?}; unknown to the type: {unknown:?}", path.display()));
    }
    Ok(())
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if p.extension().map(|x| x == "json").unwrap_or(false) {
            out.push(p);
        }
    }
}

#[test]
fn fixtures_match_the_api_types() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let mut files = Vec::new();
    walk(&root, &mut files);
    files.sort();
    let (mut checked, mut skipped, mut errors) = (0, Vec::new(), Vec::new());
    for f in &files {
        // `breakdown.day.json`, `forecast-log.1794513600.json`: the method is the part before the first dot.
        let name = f.file_name().and_then(|s| s.to_str()).unwrap_or("");
        let stem = name.split('.').next().unwrap_or("").replace('_', "-");
        let text = std::fs::read_to_string(f).unwrap();
        let v: Value = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(e) => {
                errors.push(format!("{}: invalid JSON: {e}", f.display()));
                continue;
            }
        };
        // API error documents are valid answers of any method.
        if v.get("error").is_some() && v.as_object().map(|o| o.len() == 1).unwrap_or(false) {
            checked += 1;
            continue;
        }
        let r = match stem.as_str() {
            "dashboard" => roundtrip::<Dashboard>(f, &v),
            "breakdown" => roundtrip::<Breakdown>(f, &v),
            "timeline" => roundtrip::<Timeline>(f, &v),
            "sessions" => roundtrip::<Sessions>(f, &v),
            "heatmap" => roundtrip::<Heatmap>(f, &v),
            "tokens" => roundtrip::<Tokens>(f, &v),
            "forecast-log" => roundtrip::<ForecastLog>(f, &v),
            "doctor" => roundtrip::<Doctor>(f, &v),
            "calendar-list" | "calendar-add" | "calendar-remove" => roundtrip::<CalendarList>(f, &v),
            "reset-list" | "reset-add" | "reset-remove" | "reset-use" | "reset-plan" => roundtrip::<GrantList>(f, &v),
            "day-list" => roundtrip::<DayList>(f, &v),
            "day-set" => roundtrip::<DaySet>(f, &v),
            "config-get" | "config-set" => serde_json::from_value::<cld_core::config::Config>(v.clone()).map(|_| ()).map_err(|e| format!("{}: {e}", f.display())),
            _ => {
                skipped.push(f.display().to_string());
                continue;
            }
        };
        match r {
            Ok(()) => checked += 1,
            Err(e) => errors.push(e),
        }
    }
    eprintln!("fixtures: {} files, {checked} checked, {} skipped (unknown stem)", files.len(), skipped.len());
    for s in &skipped {
        eprintln!("  skipped {s}");
    }
    assert!(errors.is_empty(), "fixture mismatches:\n{}", errors.join("\n"));
}

#[test]
fn dashboard_default_roundtrips() {
    let d = Dashboard::default();
    let v = serde_json::to_value(&d).unwrap();
    for k in ["schema", "generated_at", "app_version", "tz", "account", "collector", "engine", "today", "live", "alerts"] {
        assert!(v.get(k).is_some(), "missing {k}");
    }
    roundtrip::<Dashboard>(Path::new("default"), &v).unwrap();
}
