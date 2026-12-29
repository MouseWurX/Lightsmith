//! Builds a knowledge pack from its lines, and asks a library what a model would get, with no window and no model.
//!
//!     cargo run --release -p lightsmith-brain --example library_pack -- build <library> <pack.json> <pieces.jsonl>
//!     cargo run --release -p lightsmith-brain --example library_pack -- ask <library> "<question>" ...
//!     cargo run --release -p lightsmith-brain --example library_pack -- call <library> '<arguments of the lookup tool>' ...
//!     cargo run --release -p lightsmith-brain --example library_pack -- again <library> "<a model's web search>" ...
//!
//! `again` shows what goes under a web search, with results and without. `call` answers each lookup with an action as one turn would. `<library>` is a folder of packs, such as Lightsmith's <home>/knowledge. pack.json gives the id, name, kind, licence,
//! source and the day it was built.

use lightsmith_brain::{knowledge, library, lightwell, lightwell_again, lightwell_browse};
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
        ["again", lib, searches @ ..] => {
            for q in searches {
                let began = std::time::Instant::now();
                let found = [false, true].map(|none| lightwell_again::beside_search(Path::new(lib), &json!({}), q, none, &mut Default::default()));
                println!("=== {q} ({} ms)\nfits:{}\nnear:{}\n", began.elapsed().as_millis(), found[0], found[1]);
            }
        }
        ["call", lib, calls @ ..] => {
            let mut trail = lightwell_browse::Trail::default();
            for a in calls {
                let args: Value = serde_json::from_str(a).map_err(|e| format!("{a}: {e}"))?;
                let ask = lightwell_browse::Ask::of(&args);
                let began = std::time::Instant::now();
                let said = if ask.plain() {
                    let q = args["query"].as_str().unwrap_or("");
                    let found = lightwell::search(Path::new(lib), &json!({}), q, 5);
                    let none = knowledge::Shelf::default();
                    if found.is_empty() {
                        lightwell_browse::nothing(Path::new(lib), &json!({}), q, false)
                    } else {
                        format!("{}\n{}", knowledge::tool_answer(&none, &none, &found, q), lightwell_browse::on_from(Path::new(lib), &json!({}), &found, q, &trail))
                    }
                } else {
                    lightwell_browse::run(Path::new(lib), &json!({}), &ask, &mut trail)
                };
                println!("=== {a} ({} ms)\n{}\n", began.elapsed().as_millis(), said.trim_end());
            }
        }
        ["note", lib] => println!("{}", lightwell_browse::note(Path::new(lib), &json!({}))),
        _ => return Err("use: build <library> <pack.json> <pieces.jsonl>, ask <library> <question>..., call <library> <arguments>..., or note <library>".into()),
    }
    Ok(())
}
