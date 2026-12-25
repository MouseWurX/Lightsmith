//! Builds a knowledge pack from its lines, and asks a library what a model would get, with no window and no model.
//!
//!     cargo run --release -p lightsmith-brain --example library_pack -- build <library> <pack.json> <pieces.jsonl>
//!     cargo run --release -p lightsmith-brain --example library_pack -- ask <library> "<question>" ...
//!
//! `<library>` is a folder of packs, such as Lightsmith's <home>/knowledge. pack.json gives the id, name, kind, licence,
//! source and the day it was built.

use lightsmith_brain::{knowledge, library, lightwell};
use serde_json::{json, Value};
use std::io::BufRead;
use std::path::Path;

fn main() -> Result<(), String> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    match a.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["build", lib, about, pieces] => {
            let about: Value = serde_json::from_str(&std::fs::read_to_string(about).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            let meta = library::Pack::from_json(&about).ok_or("pack.json needs a valid id")?;
            let lines = std::io::BufReader::new(std::fs::File::open(pieces).map_err(|e| e.to_string())?).lines().map_while(Result::ok);
            std::fs::create_dir_all(lib).map_err(|e| e.to_string())?;
            let done = library::build(Path::new(lib), &meta, lines, &meta.built)?;
            println!("{} pieces, {} skipped {:?}", done.facts, done.skipped, done.problems);
        }
        ["ask", lib, questions @ ..] => {
            let none = knowledge::Shelf::default();
            for q in questions {
                let began = std::time::Instant::now();
                let found = lightwell::search(Path::new(lib), &json!({}), q, 5);
                println!("=== {q} ({} ms)\n{}\n", began.elapsed().as_millis(), knowledge::tool_answer(&none, &none, &found, q));
            }
        }
        _ => return Err("use: build <library> <pack.json> <pieces.jsonl>, or ask <library> <question>...".into()),
    }
    Ok(())
}
