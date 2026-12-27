//! Looking again without being asked (owner, 27 Dec 2026: models seldom open Lightwell unless told to). The app looks each
//! message up before the model answers (`lightwell::about_message`), by the message's own words. This is for when that
//! found nothing: the model often has better words, in a web search or in its answer, and doesn't think of the library.
//!
//! - `beside_search`: a web search is a lookup too. What the packs have on its words goes under the results.
//! - `after_unknown`: an answer that says "I don't know" is sent back once, with the nearest entries and where to look.
//! Neither runs a model. Both follow Look up knowledge; `lookAgain: false` in settings.json, on no page, turns only these
//! two off, so a test can compare the app with and without them. Handoff: docs/handoffs/lookup-unprompted.md.

use crate::agent::facts;
use crate::library::Hit;
use crate::{knowledge, library, library_embed, lightwell, looked_up};
use serde_json::Value;
use std::collections::HashSet;
use std::path::Path;

/// settings.json key for tests, on unless false.
const SWITCH: &str = "lookAgain";

/// Entries under a web search, and nearest entries after "I don't know".
const MOST: usize = 3;
/// Of an entry that is only near, this much is shown: enough to see whether it is the one.
const NEAR_CHARS: usize = 400;

/// How what `after_unknown` sends back begins, which is how a trial finds it (trial.rs).
pub const SENT_BACK: &str = "You said you don't know, but not every place was looked in.";

/// What the chat shows while an answer is sent back.
pub const LOOKING: &str = "Looking again before saying it isn't known";

fn on(cfg: &Value) -> bool {
    cfg[SWITCH] != false
}

const BESIDE: &str = "The user's knowledge library was searched for this too. Use what answers the question, and name the source:";

const NEAREST: &str = "The web search found nothing. These entries in the user's knowledge library come nearest to the search. They may be about something else, so use one only if it answers the question:";

/// How an entry is told from others in the set of those a turn has been given.
pub fn key(h: &Hit) -> String {
    format!("{}/{}", h.pack, h.fact.id)
}

fn shown(hits: &[Hit]) -> String {
    let none = knowledge::Shelf::default();
    knowledge::tool_answer(&none, &none, hits, "")
}

/// The entries nearest to these words, about them or not, that the turn hasn't been given yet; each cut short.
fn nearest(lib: &Path, cfg: &Value, asks: &[String], given: &mut HashSet<String>) -> Vec<Hit> {
    // The best of each question before the second best of any; by meaning too where Search by meaning is on, since "boozer"
    // and "public house" share no word.
    let found: Vec<Vec<Hit>> = asks.iter().flat_map(|q| [library::search_near(lib, cfg, q, 2 * MOST), library_embed::search(lib, cfg, q, MOST)]).collect();
    let mut hits: Vec<Hit> = (0..2 * MOST).flat_map(|i| found.iter().filter_map(move |f| f.get(i).cloned())).filter(|h| h.kind != looked_up::KIND && !given.contains(&key(h))).collect();
    let mut seen = HashSet::new();
    hits.retain(|h| seen.insert(key(h)));
    hits.truncate(MOST);
    given.extend(hits.iter().map(key));
    for h in &mut hits {
        if h.fact.text.chars().count() > NEAR_CHARS {
            h.fact.text = format!("{} ... (cut here; lookup gives the rest)", h.fact.text.chars().take(NEAR_CHARS).collect::<String>());
        }
    }
    hits
}

/// What the packs have on a web search's words that the turn hasn't been given yet, or "". `none`: the web had nothing,
/// so what only comes near is shown too, and called that.
pub fn beside_search(lib: &Path, cfg: &Value, query: &str, none: bool, given: &mut HashSet<String>) -> String {
    if !on(cfg) || !knowledge::tool_on(cfg) {
        return String::new();
    }
    let mut hits = lightwell::about_message(lib, cfg, query);
    hits.retain(|h| !given.contains(&key(h)));
    hits.truncate(MOST);
    if none {
        // What fits may still be the wrong thing (a village of the river's name): the nearest come along.
        given.extend(hits.iter().map(key));
        hits.extend(nearest(lib, cfg, &[query.to_string()], given));
        hits.truncate(MOST);
        return if hits.is_empty() { String::new() } else { format!("\n{NEAREST}\n{}", shown(&hits)) };
    }
    if hits.is_empty() {
        return String::new();
    }
    given.extend(hits.iter().map(key));
    format!("\n{BESIDE}\n{}", shown(&hits))
}

fn ran(turn: &[Value], name: &str) -> bool {
    turn.iter().any(|m| m["role"] == "tool" && m["tool_name"] == name)
}

/// The answer to `text` said it doesn't know. What to send back, and whether that asks for a web search; None when the
/// places there are were looked in during this `turn`, or the message asks for nothing that can be looked up.
/// `web`: a web search can run.
pub fn after_unknown(lib: &Path, cfg: &Value, text: &str, turn: &[Value], web: bool, given: &mut HashSet<String>) -> Option<(String, bool)> {
    if !on(cfg) {
        return None;
    }
    // What only the user can know isn't sent to a search engine.
    let words: Vec<String> = text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect();
    let own = words.iter().any(|w| ["i", "my", "me", "mine", "we", "our", "us"].contains(&w.as_str()));
    // "What did I have for breakfast?" is about the user's own day: only they know, and asking again just takes time. "How do
    // I" and "can I" may well be answered in the library.
    if words.windows(2).any(|w| ["did", "am", "was", "have", "had"].contains(&w[0].as_str()) && w[1] == "i") {
        return None;
    }
    let library = knowledge::tool_on(cfg) && library::any_on(lib, cfg) && !ran(turn, "lookup");
    let web = web && !own && !facts::looked_up_web(turn);
    let asks = lightwell::questions_in(text);
    if !text.contains('?') || asks.is_empty() || !(library || web) {
        return None;
    }
    let hits = if library { nearest(lib, cfg, &asks, given) } else { Vec::new() };
    let near = if hits.is_empty() { String::new() } else { format!(" These entries in the user's knowledge library come nearest to the question. They may be about something else:\n{}\n", shown(&hits)) };
    let next = match (library, web) {
        (true, true) => "call lookup with other words for it, or web_search",
        (true, false) => "call lookup with other words for it",
        _ => "call web_search",
    };
    let next = if hits.is_empty() { format!(" Before you say so, {next}.") } else { format!("If one of them answers it, answer from it and name the source. If not, {next}.") };
    Some((format!("{SENT_BACK}{near}{next} Then write your whole answer again: it replaces your last one. If nothing has it, say so in a line."), web))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn lib(name: &str, rows: &[(&str, &str)]) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("lightsmith-again-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let meta = library::Pack::from_json(&json!({ "id": "atlas", "name": "Atlas", "kind": "reference" })).unwrap();
        let lines = rows.iter().enumerate().map(|(i, (t, x))| json!({ "id": format!("a{i}"), "title": t, "text": x, "source": "atlas" }).to_string());
        library::build(&d, &meta, lines, "2026-12-27").unwrap();
        d
    }

    const INN: (&str, &str) = ("The Gannet Inn", "The Gannet Inn is the oldest public house in Port Sellick. It was founded in 1684.");
    const OTHERS: &[(&str, &str)] = &[("Halloumi", "Halloumi is a firm cheese from Cyprus."), ("Basalt", "Basalt is a dark volcanic rock."), ("Peat", "Peat is partly decayed plant matter."), INN];

    #[test]
    fn a_web_search_brings_what_the_library_has_once() {
        let (l, cfg) = (lib("web", OTHERS), json!({}));
        let mut given = HashSet::new();
        let got = beside_search(&l, &cfg, "Gannet Inn founded year", false, &mut given);
        assert!(got.starts_with(&format!("\n{BESIDE}")) && got.contains("1684"), "{got}");
        assert_eq!(beside_search(&l, &cfg, "Gannet Inn founded year", false, &mut given), "", "once a turn");
        assert_eq!(beside_search(&l, &cfg, "tram timetable Quillbeck", false, &mut HashSet::new()), "", "nothing on it");
        let near = beside_search(&l, &cfg, "oldest pub harbour town", true, &mut given);
        assert_eq!(near, "", "the one entry with a word of it was given");
        let near = beside_search(&l, &cfg, "oldest pub harbour town", true, &mut HashSet::new());
        assert!(near.contains("1684") && near.contains("may be about something else"), "{near}");
        assert_eq!(beside_search(&l, &json!({ "knowledgeLookup": false }), "Gannet Inn founded year", false, &mut HashSet::new()), "");
        assert_eq!(beside_search(&l, &json!({ "lookAgain": false }), "Gannet Inn founded year", false, &mut HashSet::new()), "", "off for a test");
        assert_eq!(after_unknown(&l, &json!({ "lookAgain": false }), "When was the Gannet Inn founded?", &[], true, &mut HashSet::new()), None);
        let _ = std::fs::remove_dir_all(&l);
    }

    #[test]
    fn an_answer_that_says_it_doesnt_know_is_sent_back_only_with_somewhere_left_to_look() {
        let (l, cfg) = (lib("unknown", OTHERS), json!({}));
        let after = |text: &str, turn: &[Value], web: bool| after_unknown(&l, &cfg, text, turn, web, &mut HashSet::new());
        let done = |name: &str| json!({ "role": "tool", "tool_name": name, "content": "Nothing found" });
        let ask = "Which year did the oldest pub in the harbour town open?";
        let (note, web) = after(ask, &[], true).unwrap();
        assert!(web && note.contains("1684") && note.contains("web_search") && note.contains("may be about something else"), "{note}");
        // Looked up already: the web is left. Then nothing is.
        let (note, web) = after(ask, &[done("lookup")], true).unwrap();
        assert!(web && !note.contains("1684") && !note.contains("call lookup"), "{note}");
        assert!(after(ask, &[done("lookup"), done("web_search")], true).is_none());
        assert!(after(ask, &[done("lookup")], false).is_none(), "web search off");
        // What only the user knows is not for the web, and a message that asks nothing is left alone.
        let (note, web) = after("When did my local public house open?", &[], true).unwrap();
        assert!(!web && note.contains("1684") && !note.contains("web_search"), "{note}");
        assert!(after("What did I have for breakfast at the public house?", &[], true).is_none(), "only the user knows, whatever is near it");
        assert!(after("How do I get to the public house in Port Sellick?", &[], true).is_some());
        assert!(after("Thanks, that worked!", &[], true).is_none());
        assert!(after("Write a poem about rain.", &[], true).is_none());
        let _ = std::fs::remove_dir_all(&l);
    }
}
