//! Replay an `EngineInput` dump: `cargo run -p cld-engine --example compute -- input.json`
//! (or `-` / no argument to read stdin). Prints the `EngineOutput` JSON.

use std::io::Read;

fn main() {
    let mut s = String::new();
    match std::env::args().nth(1) {
        Some(p) if p != "-" => match std::fs::read_to_string(&p) {
            Ok(v) => s = v,
            Err(e) => {
                eprintln!("cannot read {p}: {e}");
                std::process::exit(2);
            }
        },
        _ => {
            if let Err(e) = std::io::stdin().read_to_string(&mut s) {
                eprintln!("cannot read stdin: {e}");
                std::process::exit(2);
            }
        }
    }
    let input: cld_engine::EngineInput = match serde_json::from_str(&s) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("invalid EngineInput JSON: {e}");
            std::process::exit(2);
        }
    };
    let out = cld_engine::compute(&input);
    match serde_json::to_string_pretty(&out) {
        Ok(j) => println!("{j}"),
        Err(e) => {
            eprintln!("cannot serialise the output: {e}");
            std::process::exit(1);
        }
    }
}
