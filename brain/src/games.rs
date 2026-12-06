// The games and Adventure reads: GET /api/games (games.js Games.view), GET /api/adventure (adventure.js Adventure.view)
// and GET /api/adventure/players (Adventure.players). The fixed lists come from Bob's source through
// brain/tools/day-tables.mjs.
//
// Cut-over: the game being played is Node's memory. Node starts with none; a game is picked up from games/current.json
// only when "Keep an unfinished game" is ticked (restore), which is what Rust gives. Adventure's live game, its turn
// and Take that back are Node's memory, so Rust gives Node's answer with no game at the table. The Bobs on Bob-Net
// (brain.lenders) are Node's memory too: Rust lists none.

use crate::days::{self, tables};
use crate::js::{self, get, truthy};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

fn data(cfg: &Value) -> PathBuf {
    let d = js::string_or_empty(get(cfg, "dataDir"));
    Path::new(if d.is_empty() { "." } else { &d }).to_path_buf()
}

fn t(k: &str) -> &'static Value {
    &tables()["games"][k]
}

/// `a || b`.
fn or(v: Option<&Value>, b: Value) -> Value {
    match v {
        Some(x) if truthy(Some(x)) => x.clone(),
        _ => b,
    }
}

/// `a ?? b`.
fn nullish(v: Option<&Value>, b: Value) -> Value {
    match v {
        Some(x) if !x.is_null() => x.clone(),
        _ => b,
    }
}

/// Sets a key as JSON.stringify writes it: a value that is undefined (None) leaves the key out.
fn put(o: &mut Map<String, Value>, k: &str, v: Option<&Value>) {
    match v {
        Some(x) => {
            o.insert(k.into(), x.clone());
        }
        None => {
            o.remove(k);
        }
    }
}

/// `x.length` of a list or text (undefined for anything else).
fn length(v: Option<&Value>) -> Option<Value> {
    match v {
        Some(Value::Array(a)) => Some(json!(a.len())),
        Some(Value::String(s)) => Some(json!(js::len16(s))),
        _ => None,
    }
}

/// Node's TypeError words for reading a key of undefined or null.
fn type_error(v: Option<&Value>, key: &str) -> String {
    format!("Cannot read properties of {} (reading '{key}')", if v.is_some_and(Value::is_null) { "null" } else { "undefined" })
}

/// `v.key`, or the TypeError Node stops on when v is undefined or null.
fn field<'a>(v: Option<&'a Value>, key: &str) -> Result<Option<&'a Value>, String> {
    match v {
        None | Some(Value::Null) => Err(type_error(v, key)),
        Some(x) => Ok(x.get(key)),
    }
}

// ---------------------------------------------------------------- Games (games.js)

/// cleanGames: the games settings. Err is Node's TypeError for settings that are null.
pub fn clean_games(g: Option<&Value>) -> Result<Value, String> {
    let g = match g {
        None => Value::Object(Map::new()),
        Some(Value::Null) => return Err(type_error(g, "brain")),
        Some(x) => x.clone(),
    };
    let talk = g.get("talk").and_then(Value::as_str).filter(|k| t("talk").get(*k).is_some_and(|v| truthy(Some(v)))).unwrap_or("every");
    Ok(json!({
        "brain": if g.get("brain").and_then(Value::as_str) == Some("main") { "main" } else { "quick" },
        "talk": talk,
        "keep": g.get("keep") == Some(&Value::Bool(true)),
        "kid": g.get("kid") == Some(&Value::Bool(true)),
    }))
}

/// games.js refusal: why no game can start (no brain equipped).
fn games_refusal(cfg: &Value) -> &'static str {
    if !truthy(js::at(cfg, &["models", "bob"])) && !truthy(js::at(cfg, &["sessionBrains", "small"])) {
        "No brain is equipped yet. Equip a Brain on Get models first."
    } else {
        ""
    }
}

/// games-plus.js listStories: the kept Story dice pages, newest first.
fn list_stories(cfg: &Value) -> Vec<Value> {
    let dir = data(cfg).join("games").join("stories");
    let Ok(rd) = std::fs::read_dir(&dir) else { return vec![] };
    let mut names: Vec<String> = rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|f| f.ends_with(".html")).collect();
    names.sort();
    let mut out = vec![];
    for f in names {
        // statSync throws for a name that went away (or a link to nothing): the whole list is then empty.
        let Ok(st) = std::fs::metadata(dir.join(&f)) else { return vec![] };
        let at = st.modified().ok().and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs_f64() * 1000.0).unwrap_or(0.0);
        out.push((f, at));
    }
    out.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    out.into_iter().map(|(file, at)| json!({ "file": file, "at": at })).collect()
}

/// The day before a YYYY-MM-DD day (`new Date(day + 'T12:00:00')`, a day back). An unreadable day gives Node's
/// "NaN-NaN-NaN".
fn yesterday(day: &str) -> String {
    let p: Vec<&str> = day.split('-').collect();
    let ok = p.len() == 3 && p[0].len() == 4 && p[1].len() == 2 && p[2].len() == 2 && p.iter().all(|x| x.bytes().all(|b| b.is_ascii_digit()));
    if !ok {
        return "NaN-NaN-NaN".into();
    }
    let (y, m, d): (i64, i64, i64) = (p[0].parse().unwrap(), p[1].parse().unwrap(), p[2].parse().unwrap());
    let (y2, m2, d2) = days::civil_from_days(days::days_from_civil(y, m, d) - 1);
    format!("{y2:04}-{m2:02}-{d2:02}")
}

/// The daily puzzles' line in Games.view for `day`: today's result, the streak while its last day is today or
/// yesterday, and the best.
fn daily_view(scores: &Value, day: &str) -> Value {
    let before = yesterday(day);
    let mut daily = Map::new();
    for k in t("hasDaily").as_array().into_iter().flatten().filter_map(Value::as_str) {
        let d = or(scores.get("_daily").and_then(|x| x.get(k)), json!({}));
        let fresh = d.get("last").and_then(Value::as_str).is_some_and(|l| l == day || l == before);
        daily.insert(k.into(), json!({ "today": or(d.get("days").and_then(|x| x.get(day)), json!("")), "streak": if fresh { or(d.get("streak"), json!(0)) } else { json!(0) }, "best": or(d.get("best"), json!(0)) }));
    }
    Value::Object(daily)
}

/// games.js bobOwes: whether Bob's move is due in a game picked up again.
fn bob_owes(g: &Value) -> bool {
    if g.get("status").and_then(Value::as_str) != Some("playing") {
        return false;
    }
    let kind = g.get("kind").and_then(Value::as_str).unwrap_or("");
    let s = |k: &str| g.get(k).and_then(Value::as_str);
    match kind {
        "twenty" => {
            let qs = g.get("questions").and_then(Value::as_array);
            s("role") == Some("think") && !truthy(g.get("pending")) && qs.is_none_or(|q| q.last().is_none_or(|l| truthy(l.get("a"))))
        }
        "story" => s("whose") == Some("bob"),
        "four" | "fleet" | "liar" => s("turn") == Some("bob"),
        "trivia" => {
            let at = g.get("at").map(|a| js::string(Some(a))).unwrap_or_else(|| "undefined".into());
            truthy(g.get("answers").and_then(|a| match a {
                Value::Array(l) => at.parse::<usize>().ok().and_then(|i| l.get(i)),
                Value::Object(o) => o.get(&at),
                _ => None,
            }).and_then(|x| x.get("you")))
        }
        _ => false,
    }
}

/// games.js maskWord.
fn mask_word(word: &str, guessed: Option<&Value>) -> String {
    word.chars()
        .map(|c| {
            let hit = match guessed {
                Some(Value::Array(a)) => a.iter().any(|g| g.as_str() == Some(&c.to_string())),
                Some(Value::String(s)) => s.contains(c),
                _ => false,
            };
            if hit { c.to_string() } else { "_".into() }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// `list[g.at]`, read as JavaScript indexes a list.
fn index<'a>(list: Option<&'a Value>, at: Option<&Value>) -> Option<&'a Value> {
    let i = at.and_then(Value::as_f64).filter(|f| f.fract() == 0.0 && *f >= 0.0)? as usize;
    list?.as_array()?.get(i)
}

/// games.js publicGame for a game that is still being played (a game picked up again always is). Err is the 409 Node
/// answers with: a kept chess game, whose board needs the chess rules (not ported yet), or a game missing what its
/// kind needs.
fn public_game(g: &Value, kind: &str) -> Result<Value, String> {
    let meta = &t("games")[kind];
    let mut o = Map::new();
    put(&mut o, "id", g.get("id"));
    o.insert("kind".into(), json!(kind));
    put(&mut o, "name", meta.get("name"));
    put(&mut o, "icon", meta.get("icon"));
    put(&mut o, "status", g.get("status"));
    o.insert("won".into(), or(g.get("won"), json!("")));
    put(&mut o, "log", g.get("log"));
    put(&mut o, "started", g.get("started"));
    o.insert("level".into(), or(g.get("level"), json!("")));
    o.insert("daily".into(), or(g.get("daily"), json!("")));
    o.insert("carry".into(), json!(bob_owes(g)));
    put(&mut o, "hints", g.get("hints"));
    o.insert("kid".into(), json!(truthy(g.get("kid"))));
    o.insert("two".into(), or(g.get("two"), Value::Null));
    o.insert("twoTurn".into(), nullish(g.get("twoTurn"), json!(0)));
    o.insert("champ".into(), or(g.get("champ"), json!("")));
    o.insert("kept".into(), or(g.get("kept"), json!("")));
    let k = |o: &mut Map<String, Value>, keys: &[&str]| keys.iter().for_each(|key| put(o, key, g.get(*key)));
    let gs = |key: &str| g.get(key).and_then(Value::as_str).unwrap_or("").to_string();
    let arr = |key: &str| g.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
    match kind {
        "chess" => return Err("not ported yet: a kept chess game (its board needs the chess rules)".into()),
        "sudoku" => {
            k(&mut o, &["grid", "given", "mistakes", "level"]);
            let lv = t("sudokuLevels").get(gs("level"));
            o.insert("levelName".into(), field(lv, "name")?.cloned().unwrap_or(Value::Null));
            if lv.and_then(|l| l.get("name")).is_none() {
                o.remove("levelName");
            }
            o.insert("focus".into(), nullish(g.get("focus"), json!(-1)));
            o.insert("answer".into(), Value::Null);
        }
        "crossword" => {
            k(&mut o, &["day", "letters"]);
            o.insert("blocks".into(), t("crossword")["blocks"].clone());
            let clues: Vec<Value> = t("crossword")["slots"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|s| {
                    let id = s["id"].as_str().unwrap_or("");
                    json!({ "id": id, "num": s["num"], "dir": s["dir"], "cells": s["cells"], "clue": or(g.get("clues").and_then(|c| c.get(id)), json!("…")) })
                })
                .collect();
            o.insert("clues".into(), json!(clues));
            o.insert("wrong".into(), or(g.get("wrong"), json!([])));
            k(&mut o, &["checks", "reveals"]);
            o.insert("answer".into(), Value::Null);
        }
        "grid" => {
            k(&mut o, &["grid", "found", "ends", "seconds", "level", "bobPlays"]);
            if g.get("all").is_none_or(Value::is_null) {
                return Err(type_error(g.get("all"), "length"));
            }
            put(&mut o, "total", length(g.get("all")).as_ref());
            for key in ["bob", "all", "points"] {
                o.insert(key.into(), Value::Null);
            }
        }
        "noughts" => {
            k(&mut o, &["board", "mark", "level"]);
            put(&mut o, "levelName", t("noughtsLevels").get(gs("level")));
            k(&mut o, &["line"]);
        }
        "codes" => {
            k(&mut o, &["role", "tries", "max"]);
            o.insert("pegs".into(), t("pegs").clone());
            o.insert("colours".into(), t("colours").clone());
            k(&mut o, &["repeats"]);
            o.insert("codeSet".into(), json!(truthy(g.get("code"))));
            o.insert("code".into(), if gs("role") == "make" { g.get("code").cloned().unwrap_or(Value::Null) } else { json!("") });
            if gs("role") == "make" && g.get("code").is_none() {
                o.remove("code");
            }
        }
        "riddles" => {
            k(&mut o, &["at"]);
            if g.get("riddles").is_none_or(Value::is_null) {
                return Err(type_error(g.get("riddles"), "length"));
            }
            put(&mut o, "of", length(g.get("riddles")).as_ref());
            let n = index(g.get("riddles"), g.get("at"));
            let r = n.and_then(Value::as_f64).filter(|f| f.fract() == 0.0 && *f >= 0.0).and_then(|i| t("riddles").get(i as usize));
            o.insert("riddle".into(), or(r, json!("")));
            k(&mut o, &["tries"]);
            o.insert("max".into(), t("riddleTries").clone());
            k(&mut o, &["solved", "results"]);
        }
        "twenty" => {
            k(&mut o, &["role", "secretKind", "asked"]);
            o.insert("max".into(), t("questions").clone());
            k(&mut o, &["questions"]);
            o.insert("guessing".into(), json!(truthy(g.get("pending"))));
            o.insert("pendingGuess".into(), or(g.get("pending"), json!("")));
            o.insert("secret".into(), json!(""));
        }
        "hangman" => {
            put(&mut o, "shelf", t("shelves").get(gs("shelf")));
            let word = g.get("word");
            let w = match word {
                Some(Value::String(s)) => s.clone(),
                _ => return Err(if word.is_none_or(Value::is_null) { "Cannot read properties of undefined (reading 'Symbol(Symbol.iterator)')".into() } else { "word is not iterable".into() }),
            };
            o.insert("masked".into(), json!(mask_word(&w, g.get("guessed"))));
            k(&mut o, &["guessed", "wrong"]);
            o.insert("lives".into(), or(g.get("lives"), t("lives").clone()));
            k(&mut o, &["hints"]);
            o.insert("word".into(), json!(""));
            o.insert("length".into(), json!(js::len16(&w)));
        }
        "ladder" => {
            k(&mut o, &["start", "end", "steps", "shortest", "together", "whose", "hints"]);
            o.insert("path".into(), Value::Null);
        }
        "letters" => {
            k(&mut o, &["guesses"]);
            o.insert("max".into(), or(g.get("max"), t("tries").clone()));
            k(&mut o, &["hints"]);
            o.insert("anyLetters".into(), json!(gs("level") == "easy"));
            o.insert("answer".into(), json!(""));
        }
        "story" => {
            k(&mut o, &["dice", "used", "lines", "whose", "round"]);
            o.insert("max".into(), t("storyRounds").clone());
            o.insert("title".into(), or(g.get("title"), json!("")));
        }
        "four" => {
            k(&mut o, &["board"]);
            o.insert("cols".into(), t("cols").clone());
            o.insert("rows".into(), t("rows").clone());
            k(&mut o, &["turn"]);
            o.insert("last".into(), nullish(g.get("last"), json!(-1)));
            o.insert("win".into(), or(g.get("win"), Value::Null));
        }
        "fleet" => {
            let (mine, theirs) = (arr("mine"), arr("theirs"));
            let (shots_you, shots_bob) = (arr("shotsYou"), arr("shotsBob"));
            let (sunk_you, sunk_bob) = (arr("sunkByYou"), arr("sunkByBob"));
            let has = |ships: &[Value], i: &Value| ships.iter().any(|s| s.get("cells").and_then(Value::as_array).is_some_and(|c| c.contains(i)));
            let sunk_cells: Vec<Value> = theirs.iter().filter(|s| s.get("name").is_some_and(|n| sunk_you.contains(n))).flat_map(|s| s.get("cells").and_then(Value::as_array).cloned().unwrap_or_default()).collect();
            o.insert("size".into(), t("sea").clone());
            k(&mut o, &["turn"]);
            o.insert("fired".into(), json!(!shots_you.is_empty()));
            let ship = |s: &Value, sunk: Option<bool>| {
                let mut x = Map::new();
                put(&mut x, "name", s.get("name"));
                put(&mut x, "size", s.get("size"));
                put(&mut x, "cells", s.get("cells"));
                if let Some(b) = sunk {
                    x.insert("sunk".into(), json!(b));
                }
                Value::Object(x)
            };
            o.insert(
                "mine".into(),
                json!({
                    "ships": mine.iter().map(|s| ship(s, Some(s.get("name").is_some_and(|n| sunk_bob.contains(n))))).collect::<Vec<_>>(),
                    "shots": shots_bob.iter().map(|i| json!({ "i": i, "hit": has(&mine, i) })).collect::<Vec<_>>(),
                }),
            );
            o.insert("theirs".into(), json!({ "shots": shots_you.iter().map(|i| json!({ "i": i, "hit": has(&theirs, i) })).collect::<Vec<_>>(), "sunk": sunk_cells, "ships": null }));
            let fleet: Vec<Value> = t("fleet").as_array().into_iter().flatten().map(|f| json!({ "name": f[0], "size": f[1], "yours": !sunk_bob.contains(&f[0]), "mine": !sunk_you.contains(&f[0]) })).collect();
            o.insert("fleet".into(), json!(fleet));
        }
        "liar" => {
            put(&mut o, "yours", g.get("you"));
            o.insert("mine".into(), Value::Null);
            let (you, bob) = (length(g.get("you")), length(g.get("bob")));
            put(&mut o, "mineCount", bob.as_ref());
            k(&mut o, &["bid", "bidBy", "turn", "wild", "round"]);
            o.insert("reveal".into(), or(g.get("reveal"), Value::Null));
            let total = match (you.and_then(|v| v.as_f64()), bob.and_then(|v| v.as_f64())) {
                (Some(a), Some(b)) => js::num(a + b),
                _ => Value::Null,
            };
            o.insert("total".into(), total);
        }
        "trivia" => {
            let qs = arr("questions");
            k(&mut o, &["at"]);
            o.insert("of".into(), json!(qs.len()));
            let players: Vec<Value> = arr("players")
                .iter()
                .map(|p| {
                    let mut x = Map::new();
                    for key in ["id", "name", "score"] {
                        put(&mut x, key, p.get(key));
                    }
                    x.insert("net".into(), json!(truthy(p.get("net"))));
                    Value::Object(x)
                })
                .collect();
            o.insert("players".into(), json!(players));
            let q = index(g.get("questions"), g.get("at"));
            let answered = index(g.get("answers"), g.get("at")).and_then(|a| a.get("you"));
            let question = match q {
                Some(q) if truthy(Some(q)) => {
                    let mut x = Map::new();
                    put(&mut x, "q", q.get("q"));
                    put(&mut x, "choices", q.get("choices"));
                    x.insert("shelf".into(), or(t("triviaShelves").get(q.get("shelf").map(|s| js::string(Some(s))).unwrap_or_default()), json!("")));
                    x.insert("answered".into(), json!(truthy(answered)));
                    Value::Object(x)
                }
                _ => Value::Null,
            };
            o.insert("question".into(), question);
            let at = g.get("at").and_then(Value::as_f64).unwrap_or(0.0).max(0.0) as usize;
            let answers = arr("answers");
            let done: Vec<Value> = qs
                .iter()
                .take(at)
                .enumerate()
                .map(|(i, x)| {
                    let mut d = Map::new();
                    for key in ["q", "choices", "right"] {
                        put(&mut d, key, x.get(key));
                    }
                    d.insert("answers".into(), or(answers.get(i), json!({})));
                    Value::Object(d)
                })
                .collect();
            o.insert("done".into(), json!(done));
        }
        _ => {}
    }
    Ok(Value::Object(o))
}

/// Games.restore: the unfinished game kept in games/current.json, picked up when "Keep an unfinished game" is ticked,
/// with the line Node writes into its log (at the time of the call).
fn kept_game(cfg: &Value, settings: &Value) -> Option<Value> {
    if settings["keep"] != json!(true) {
        return None;
    }
    let mut g = js::read_json_strict(&data(cfg).join("games").join("current.json"))?;
    let kind = g.get("kind").map(|k| js::string(Some(k))).unwrap_or_default();
    if !truthy(Some(&g)) || g.get("status").and_then(Value::as_str) != Some("playing") || !truthy(t("games").get(&kind)) {
        return None;
    }
    let text = if bob_owes(&g) { "Picked up where we left off. My move: press Carry on." } else { "Picked up where we left off." };
    if let Some(log) = g.get_mut("log").and_then(Value::as_array_mut) {
        log.push(json!({ "who": "app", "text": text, "at": js::now_ms() as i64 }));
    }
    Some(g)
}

/// GET /api/games: Games.view. Cut-over: Node's game in memory; Rust gives the game kept on file, or none.
pub fn get_games(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    match games_view(b, &cfg) {
        Ok(v) => Reply::ok(v),
        Err(e) if e.starts_with("not ported yet") => Reply::err(501, &e),
        Err(e) => Reply::err(409, &e),
    }
}

fn games_view(b: &Brain, cfg: &Value) -> Result<Value, String> {
    let settings = clean_games(cfg.get("games"))?;
    let game = match kept_game(cfg, &settings) {
        Some(g) => {
            if !g.get("log").is_some_and(Value::is_array) {
                return Err(format!("Cannot read properties of {} (reading 'push')", if g.get("log").is_some_and(Value::is_null) { "null" } else { "undefined" }));
            }
            let kind = js::string(g.get("kind"));
            public_game(&g, &kind)?
        }
        None => Value::Null,
    };
    let dir = data(cfg).join("games");
    let scores = match js::read_json_strict(&dir.join("scores.json")) {
        Some(v) if truthy(Some(&v)) => v,
        _ => json!({}),
    };
    let words = js::read_json_strict(&dir.join("words.json")).filter(|w| !w.is_null()).map(|w| json!({ "hangman": or(w.get("hangman"), json!({})), "twenty": or(w.get("twenty"), json!({})) })).unwrap_or_else(|| json!({ "hangman": {}, "twenty": {} }));
    let day = days::ymd(&days::local(&b.machine, js::now_ms() as i64));
    let daily = daily_view(&scores, &day);
    let count = |what: &str, table: &str| -> Value {
        let mut o = Map::new();
        for k in t(table).as_object().into_iter().flat_map(|m| m.keys()) {
            put(&mut o, k, length(Some(&or(words[what].get(k), json!([])))).as_ref());
        }
        Value::Object(o)
    };
    let mut stories = list_stories(cfg);
    stories.truncate(20);
    Ok(json!({
        "game": game,
        "busy": false,
        "scores": scores,
        "settings": settings,
        "refusal": games_refusal(cfg),
        "games": t("games"),
        "talk": t("talk"),
        "levels": t("levels"),
        "hasLevel": t("hasLevel"),
        "hasDaily": t("hasDaily"),
        "daily": daily,
        "day": day,
        "extra": { "hangman": count("hangman", "shelves"), "twenty": count("twenty", "kinds") },
        "shelves": t("shelves"),
        "kinds": t("kinds"),
        "bobNet": 0,
        "twoPlayer": t("twoPlayer"),
        "stories": stories,
    }))
}

// ---------------------------------------------------------------- Adventure (adventure.js)

fn a(k: &str) -> &'static Value {
    &tables()["adventure"][k]
}

fn adv_dir(cfg: &Value) -> PathBuf {
    data(cfg).join("adventures")
}

/// cleanExtras: the table extras, all off until ticked (a new picture for every scene needs pictures).
fn clean_extras(x: Option<&Value>) -> Value {
    let mut o = Map::new();
    for id in a("extraIds").as_array().into_iter().flatten().filter_map(Value::as_str) {
        o.insert(id.into(), json!(x.and_then(|x| x.get(id)) == Some(&Value::Bool(true))));
    }
    if o.get("pictures") != Some(&Value::Bool(true)) {
        o.insert("scenePics".into(), json!(false));
    }
    Value::Object(o)
}

/// cleanAdventure. Err is Node's TypeError for settings that are null.
fn clean_adventure(v: Option<&Value>) -> Result<Value, String> {
    let v = match v {
        None => Value::Object(Map::new()),
        Some(Value::Null) => return Err(type_error(v, "gm")),
        Some(x) => x.clone(),
    };
    let rules: Map<String, Value> = a("rules").as_object().into_iter().flat_map(|m| m.keys()).map(|id| (id.clone(), json!(js::at(&v, &["rules", id]) == Some(&Value::Bool(true))))).collect();
    let diff = v.get("difficulty").and_then(Value::as_str).filter(|d| a("difficulties").get(*d).is_some()).unwrap_or("normal");
    Ok(json!({
        "gm": if v.get("gm").and_then(Value::as_str) == Some("main") { "main" } else { "biggest" },
        "players": if v.get("players").and_then(Value::as_str) == Some("gm") { "gm" } else { "own" },
        "extras": clean_extras(v.get("extras")),
        "rules": rules,
        "difficulty": diff,
    }))
}

/// adventure.js refusal: Gaming keeps the card, or no game master brain is equipped.
fn adventure_refusal(cfg: &Value, settings: &Value) -> &'static str {
    if crate::status::current_session(cfg)["id"] == "light" {
        return "The game master needs the graphics card, and Gaming keeps it for your game. Switch the session back when you're done playing the other game.";
    }
    let deep = settings["gm"] == "biggest" && cfg.get("oneBrain") != Some(&Value::Bool(true)) && truthy(js::at(cfg, &["sessionBrains", "deep"]));
    if !deep && !truthy(js::at(cfg, &["models", "bob"])) {
        return "No brain is equipped yet. Equip a Brain on Get models first.";
    }
    ""
}

/// A list file read as `JSON.parse`, kept when it is a list, its entries with an id (or name) and a name.
fn list_file(f: &Path, need: &[&str]) -> Vec<Value> {
    match js::read_json_strict(f) {
        Some(Value::Array(l)) => l.into_iter().filter(|c| truthy(Some(c)) && need.iter().all(|k| truthy(c.get(*k)))).collect(),
        _ => vec![],
    }
}

/// adventure.js listGames: the saved campaigns, newest first. A campaign without scenes or party makes Node's map
/// throw, and the whole list comes back empty (Node behaviour kept).
fn list_games(cfg: &Value) -> Vec<Value> {
    let dir = adv_dir(cfg);
    let Ok(rd) = std::fs::read_dir(&dir) else { return vec![] };
    let mut names: Vec<String> = rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).filter(|f| f.ends_with(".json")).collect();
    names.sort();
    let mut out = vec![];
    for f in names {
        let Some(g) = js::read_json_strict(&dir.join(&f)) else { continue };
        if !truthy(Some(&g)) || !truthy(g.get("id")) {
            continue;
        }
        let scenes = match g.get("scenes") {
            Some(Value::Array(s)) => json!(s.len()),
            Some(Value::String(s)) => json!(js::len16(s)),
            Some(Value::Null) | None => return vec![],
            Some(_) => Value::Null,
        };
        let party: Vec<Value> = match g.get("party") {
            Some(Value::Array(p)) => {
                let mut names = vec![];
                for c in p {
                    match c {
                        Value::Null => return vec![],
                        c => names.push(c.get("name").cloned()),
                    }
                }
                names.into_iter().map(|n| n.unwrap_or(Value::Null)).collect()
            }
            _ => return vec![],
        };
        let mut o = Map::new();
        put(&mut o, "id", g.get("id"));
        put(&mut o, "title", g.get("title"));
        put(&mut o, "setting", g.get("settingText"));
        put(&mut o, "pace", g.get("pace"));
        if !scenes.is_null() {
            o.insert("scenes".into(), scenes);
        }
        put(&mut o, "at", g.get("at"));
        put(&mut o, "status", g.get("status"));
        o.insert("party".into(), json!(party));
        out.push(Value::Object(o));
    }
    // .sort((a, b) => b.at - a.at): a missing or unreadable time compares as equal.
    js_sort(&mut out, |x, y| {
        let d = js::number(y.get("at")) - js::number(x.get("at"));
        if d.is_nan() {
            0.0
        } else {
            d
        }
    });
    out
}

/// Array.prototype.sort with a comparator, as V8's TimSort runs it on lists shorter than 64: it counts the first run
/// (reversing a strictly falling one), then binary-inserts the rest. A comparator that answers NaN counts as 0, so a
/// row Node can't compare (no date, say) lands where V8 puts it. Longer lists sort the same way as one run; V8 would
/// merge runs there, which only differs for a comparator that contradicts itself.
pub fn js_sort<T>(v: &mut [T], user: impl Fn(&T, &T) -> f64) {
    let cmp = |a: &T, b: &T| {
        let o = user(a, b);
        if o.is_nan() {
            0.0
        } else {
            o
        }
    };
    let n = v.len();
    if n < 2 {
        return;
    }
    // CountAndMakeRun.
    let mut run = 2;
    let falling = cmp(&v[1], &v[0]) < 0.0;
    while run < n {
        let o = cmp(&v[run], &v[run - 1]);
        if (falling && o >= 0.0) || (!falling && o < 0.0) {
            break;
        }
        run += 1;
    }
    if falling {
        v[..run].reverse();
    }
    // BinaryInsertionSort.
    for start in run..n {
        let (mut left, mut right) = (0, start);
        while left < right {
            let mid = left + ((right - left) >> 1);
            if cmp(&v[start], &v[mid]) < 0.0 {
                right = mid;
            } else {
                left = mid + 1;
            }
        }
        v[left..=start].rotate_right(1);
    }
}

/// adventure.js lastParty: the newest campaign's title and party.
fn last_party(cfg: &Value, saved: &[Value]) -> Value {
    let Some(id) = saved.first().and_then(|g| g.get("id")).map(|i| js::string(Some(i))) else { return Value::Null };
    let ok = (4..=40).contains(&id.len()) && id.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-');
    match ok.then(|| js::read_json_strict(&adv_dir(cfg).join(format!("{id}.json")))).flatten() {
        Some(full) if truthy(Some(&full)) => {
            let mut o = Map::new();
            put(&mut o, "title", full.get("title"));
            put(&mut o, "party", full.get("party"));
            Value::Object(o)
        }
        _ => Value::Null,
    }
}

/// GET /api/adventure: Adventure.view with no game at the table (cut-over: the live game is Node's memory).
pub fn get_adventure(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    let settings = match clean_adventure(cfg.get("adventure")) {
        Ok(s) => s,
        Err(e) => return Reply::err(409, &e),
    };
    let extras = clean_extras(js::at(&cfg, &["adventure", "extras"]));
    let c = crate::setup::capabilities(&cfg, &b.machine);
    let has = |k: &str| truthy(c.get(k));
    let can = json!({ "dice": true, "sounds": true, "voice": true, "pictures": has("pictures"), "scenePics": has("pictures"), "portraits": has("pictures"), "music": has("music"), "madeSounds": has("sfx") });
    let saved = list_games(&cfg);
    let last = last_party(&cfg, &saved);
    Reply::ok(json!({
        "game": null,
        "busy": "",
        "rules": a("rules"),
        "difficulties": a("difficulties"),
        "badges": a("badges"),
        "saved": saved,
        "characters": list_file(&adv_dir(&cfg).join("characters.json"), &["id", "name"]),
        "met": list_file(&adv_dir(&cfg).join("met.json"), &["name"]),
        "enemies": a("enemies"),
        "lastParty": last,
        "refusal": adventure_refusal(&cfg, &settings),
        "settings": settings,
        "starts": a("starts"),
        "extras": extras,
        "can": can,
    }))
}

/// GET /api/adventure/players: the two copies of Bob the game master voices (named from the clan roll as copyName
/// names them; Node writes a new name to the roll, Rust works out the same names and writes nothing). Cut-over: the
/// Bobs on Bob-Net are Node's memory (Rust lists none).
pub fn get_players(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    match crate::safety::copy_names(&data(&cfg), &["adventure-1", "adventure-2"]) {
        Ok(names) => {
            let players: Vec<Value> = names
                .into_iter()
                .map(|n| {
                    let mut o = Map::new();
                    o.insert("who".into(), json!("bob"));
                    put(&mut o, "name", n.as_ref());
                    o.insert("note".into(), json!("a copy of me, played by the game master brain"));
                    Value::Object(o)
                })
                .collect();
            Reply::ok(json!({ "players": players }))
        }
        Err(e) => Reply::err(409, &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_day_before_crosses_months_and_years() {
        assert_eq!(yesterday("2026-03-01"), "2026-02-28");
        assert_eq!(yesterday("2024-03-01"), "2024-02-29");
        assert_eq!(yesterday("2026-01-01"), "2025-12-31");
        assert_eq!(yesterday("soon"), "NaN-NaN-NaN");
    }

    #[test]
    fn bob_owes_a_move_as_node_says() {
        assert!(bob_owes(&json!({ "status": "playing", "kind": "four", "turn": "bob" })));
        assert!(bob_owes(&json!({ "status": "playing", "kind": "twenty", "role": "think", "pending": "", "questions": [{ "q": "x", "a": "Yes." }] })));
        assert!(!bob_owes(&json!({ "status": "playing", "kind": "twenty", "role": "think", "pending": "", "questions": [{ "q": "x", "a": "" }] })));
        assert!(bob_owes(&json!({ "status": "playing", "kind": "trivia", "at": 1, "answers": [{}, { "you": "B" }] })));
        assert!(!bob_owes(&json!({ "status": "over", "kind": "four", "turn": "bob" })));
    }

    #[test]
    fn sorts_keep_order_where_the_comparator_cannot_tell() {
        let mut v = vec![json!({ "at": 1, "n": 0 }), json!({ "n": 1 }), json!({ "at": 3, "n": 2 })];
        js_sort(&mut v, |x, y| {
            let d = js::number(y.get("at")) - js::number(x.get("at"));
            if d.is_nan() {
                0.0
            } else {
                d
            }
        });
        assert_eq!(v.iter().map(|x| x["n"].as_i64().unwrap()).collect::<Vec<_>>(), vec![0, 1, 2]);
        // Orders Node 22 gives for the same lists, where rows without a date make the comparator answer NaN.
        let rows = |ats: &[Option<i64>]| ats.iter().enumerate().map(|(n, a)| match a { Some(a) => json!({ "at": a, "n": n }), None => json!({ "n": n }) }).collect::<Vec<_>>();
        let order = |v: &[Value]| v.iter().map(|x| x["n"].as_i64().unwrap()).collect::<Vec<_>>();
        let mut v = rows(&[Some(1), None, Some(5), Some(3), None, Some(9), Some(2), Some(7), None, Some(4), Some(8)]);
        js_sort(&mut v, |x, y| js::number(y.get("at")) - js::number(x.get("at")));
        assert_eq!(order(&v), vec![0, 1, 10, 7, 2, 9, 3, 4, 5, 6, 8]);
        let mut v = rows(&[Some(3), Some(2), None, Some(2), Some(1), Some(0), None]);
        js_sort(&mut v, |x, y| js::number(x.get("at")) - js::number(y.get("at")));
        assert_eq!(order(&v), vec![5, 4, 1, 3, 0, 2, 6]);
    }

    #[test]
    fn daily_streaks_hold_until_a_day_is_missed() {
        let scores = json!({ "_daily": { "letters": { "last": "2026-02-28", "streak": 4, "best": 6, "days": { "2026-03-01": "won" } }, "ladder": { "last": "2026-02-26", "streak": 2, "best": 2 } } });
        let v = daily_view(&scores, "2026-03-01");
        assert_eq!(v["letters"], json!({ "today": "won", "streak": 4, "best": 6 }));
        assert_eq!(v["ladder"], json!({ "today": "", "streak": 0, "best": 2 }));
        assert_eq!(v["crossword"], json!({ "today": "", "streak": 0, "best": 0 }));
    }

    #[test]
    fn words_are_masked_by_the_letters_guessed() {
        assert_eq!(mask_word("otter", Some(&json!(["t", "o"]))), "o t t _ _");
    }
}
