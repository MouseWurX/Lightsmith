//! The Games view's state, kept apart from drawing so it can be tested without a window or a brain: applying the
//! brain's view (GET /api/games and the "games" events), choosing which move field a typed entry becomes for each
//! kind of game, building request bodies, and the text renderings of the boards.
//!
//! Field names follow Bob's brain: src/games.js (view, publicGame, act) and src/games-plus.js (publicView, act).
use serde_json::{json, Map, Value};

/// The order of the lobby, as Bob's own page lists the games. Kinds the brain adds later follow, by id.
pub const ORDER: &[&str] = &[
    "twenty", "hangman", "ladder", "letters", "story", "four", "fleet", "liar", "trivia",
    "chess", "sudoku", "crossword", "grid", "noughts", "codes", "riddles",
];

/// Shown for a game whose board this view can't draw yet.
pub const COMING: &str = "This game's board is coming to Lightsmith; play it in Bob for now.";

// ---------- Reading the view ----------

pub fn s<'a>(v: &'a Value, k: &str) -> &'a str { v.get(k).and_then(Value::as_str).unwrap_or("") }
pub fn n(v: &Value, k: &str) -> i64 { v.get(k).and_then(|x| x.as_i64().or_else(|| x.as_f64().map(|f| f as i64))).unwrap_or(0) }
pub fn b(v: &Value, k: &str) -> bool { v.get(k).and_then(Value::as_bool).unwrap_or(false) }
pub fn arr<'a>(v: &'a Value, k: &str) -> &'a [Value] { v.get(k).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) }
fn text_of(v: &Value) -> String {
    match v { Value::String(x) => x.clone(), Value::Null => String::new(), x => x.to_string() }
}

/// Drops emoji and their joiners from text the brain sends, so Lightsmith shows none.
pub fn plain(text: &str) -> String {
    let out: String = text.chars().filter(|&c| {
        let u = c as u32;
        !(matches!(u, 0x1F000..=0x1FAFF | 0x2600..=0x27BF | 0x2B00..=0x2BFF | 0x2190..=0x21FF | 0x25A0..=0x25FF | 0x2300..=0x23FF)
            || u == 0xFE0F || u == 0xFE0E || u == 0x200D || u == 0x20E3)
    }).collect();
    // Removing a leading emoji leaves its space behind.
    let t = out.trim();
    if t.len() == out.len() { out } else { t.to_string() }
}

/// A game's lobby description in Lightsmith's voice; unknown kinds use the brain's own words, without emoji.
pub fn about(kind: &str, brain_words: &str) -> String {
    let t = match kind {
        "twenty" => "Bob thinks of something and you ask yes-or-no questions to find it, twenty at most.",
        "hangman" => "Guess the hidden word a letter at a time before you run out of lives.",
        "ladder" => "Climb from one four-letter word to another, changing one letter per step. Every step must be a real word.",
        "letters" => "Find the five-letter word in six tries. Each try marks letters in the right spot, elsewhere in the word, or not in it.",
        "story" => "Six picture dice are rolled. You and Bob take turns adding a line until every die is in the story.",
        "four" => "Drop counters into seven columns, taking turns. Four in a line wins: across, down or diagonal.",
        "fleet" => "Five hidden ships each on a ten by ten sea. Call one square per turn; sink Bob's fleet before he sinks yours.",
        "liar" => "Five hidden dice each. Bid how many of a face are on the table, or call Bob's bid a lie.",
        "trivia" => "Ten questions with four choices each. You and Bob both answer; the app marks the answers.",
        "chess" => "A game of chess against the strength you pick, with Bob commenting.",
        "sudoku" => "Fill the grid so every row, column and box holds 1 to 9. Hints explain the next step.",
        "crossword" => "A five by five crossword, new each day. Bob writes the clues; the app checks your letters.",
        "grid" => "Find words in a four by four grid of letters by joining touching squares before time runs out.",
        "noughts" => "Three in a row wins, at a level from gentle to unbeatable.",
        "codes" => "Guess a row of four colours. Black pegs mark right colour, right place; white pegs right colour, wrong place.",
        "riddles" => "Five riddles from Bob, three guesses each, with hints when you need them.",
        _ => return plain(brain_words),
    };
    t.to_string()
}

/// One game in the lobby.
#[derive(Debug, Clone, PartialEq)]
pub struct LobbyGame {
    pub id: String,
    pub name: String,
    pub about: String,
    pub has_level: bool,
    pub has_daily: bool,
    /// Today's puzzle state: "" (not played), "won" or "lost".
    pub today: String,
    pub streak: i64,
    pub best: i64,
}

/// The lobby's games in Bob's order.
pub fn lobby(v: &Value) -> Vec<LobbyGame> {
    let Some(games) = v.get("games").and_then(Value::as_object) else { return Vec::new() };
    let mut ids: Vec<&String> = games.keys().collect();
    let rank = |id: &str| ORDER.iter().position(|k| *k == id).unwrap_or(ORDER.len());
    ids.sort_by(|a, b| rank(a).cmp(&rank(b)).then(a.cmp(b)));
    let listed = |k: &str, id: &str| arr(v, k).iter().any(|x| x.as_str() == Some(id));
    ids.into_iter().map(|id| {
        let g = &games[id];
        let d = v.get("daily").and_then(|d| d.get(id.as_str())).cloned().unwrap_or(Value::Null);
        LobbyGame {
            id: id.clone(),
            name: plain(s(g, "name")),
            about: about(id, s(g, "what")),
            has_level: listed("hasLevel", id),
            has_daily: listed("hasDaily", id),
            today: s(&d, "today").to_string(),
            streak: n(&d, "streak"),
            best: n(&d, "best"),
        }
    }).collect()
}

/// The levels to offer, as (id, word), easiest first.
pub fn levels(v: &Value) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = v.get("levels").and_then(Value::as_object)
        .map(|m| m.iter().map(|(k, w)| (k.clone(), plain(&text_of(w)))).collect()).unwrap_or_default();
    let rank = |k: &str| ["easy", "normal", "hard"].iter().position(|x| *x == k).unwrap_or(3);
    out.sort_by(|a, b| rank(&a.0).cmp(&rank(&b.0)).then(a.0.cmp(&b.0)));
    if out.is_empty() { out = vec![("easy".into(), "Easy".into()), ("normal".into(), "Normal".into()), ("hard".into(), "Hard".into())]; }
    out
}

/// One scoreboard row: name, played, you won, Bob won, shared, best run.
pub fn scoreboard(v: &Value) -> Vec<(String, i64, i64, i64, i64, i64)> {
    let scores = v.get("scores").cloned().unwrap_or(Value::Null);
    lobby(v).into_iter().filter_map(|g| {
        let x = scores.get(&g.id)?;
        let played = n(x, "played");
        (played > 0).then(|| (g.name, played, n(x, "won"), n(x, "lost"), n(x, "drawn"), n(x, "best")))
    }).collect()
}

/// The result of a finished game, in words.
pub fn result_words(g: &Value) -> &'static str {
    if s(g, "status") == "playing" { return ""; }
    match s(g, "won") { "you" => "You won", "bob" => "Bob won", "both" => "Shared", "none" => "No winner", _ => "Game over" }
}

/// One line of the game's log, ready to draw.
#[derive(Debug, Clone, PartialEq)]
pub struct LogLine {
    /// "You" (or a player's name), "Bob", or "" for the app's own notes.
    pub who: String,
    pub text: String,
    /// "hint" or "guess" when the line is one.
    pub tag: &'static str,
}

pub fn log_lines(g: &Value) -> Vec<LogLine> {
    arr(g, "log").iter().map(|l| {
        let who = match s(l, "who") {
            "app" => String::new(),
            "you" => { let p = plain(s(l, "player")); if p.is_empty() { "You".into() } else { p } }
            _ => "Bob".into(),
        };
        let tag = if b(l, "hint") { "hint" } else if b(l, "guess") { "guess" } else { "" };
        LogLine { who, text: plain(s(l, "text")), tag }
    }).collect()
}

// ---------- Moves ----------

/// How a typed entry becomes the one move field the brain expects.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Field {
    /// The text as is, under this key ("ask", "guess", "word", "line", "answer", "move").
    Text(&'static str),
    /// Hangman: one letter is "letter", more is "word".
    LetterOrWord,
    /// Hidden fleet: a square like B7, sent as "shoot".
    Square,
    /// Liar's dice: "count face", like "3 5".
    Bid,
    /// Sudoku: "row column number", like "3 4 7"; 0 clears the square.
    Sudoku,
    /// Code breaker: four colour letters, like "rgby".
    Code,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TextMove {
    pub label: &'static str,
    pub field: Field,
}

/// What the player can do right now in a game that is on.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Controls {
    /// The words above the controls ("Your move.").
    pub prompt: String,
    /// Moves made by typing; the first is the one Enter sends. Empty: no text box.
    pub text: Vec<TextMove>,
    pub placeholder: &'static str,
    pub multiline: bool,
    /// Moves made with one press: (label, request body).
    pub buttons: Vec<(String, Value)>,
}

fn btn(label: impl Into<String>, body: Value) -> (String, Value) { (label.into(), body) }
fn tm(label: &'static str, field: Field) -> TextMove { TextMove { label, field } }

/// The controls for the game in the view, or None when no game is being played.
pub fn controls(g: &Value) -> Option<Controls> {
    if g.is_null() || s(g, "status") != "playing" { return None; }
    let mut c = Controls::default();
    if b(g, "carry") {
        c.prompt = "Bob's move. This game was kept from last time.".into();
        c.buttons.push(btn("Carry on", json!({ "carry": true })));
        return Some(c);
    }
    let hint = |label: &str| btn(label, json!({ "hint": true }));
    match s(g, "kind") {
        "twenty" if s(g, "role") == "think" => {
            if b(g, "guessing") {
                c.prompt = format!("Bob guesses: is it {}?", plain(s(g, "pendingGuess")));
                c.buttons = vec![btn("Right", json!({ "right": true })), btn("Wrong", json!({ "right": false }))];
            } else {
                c.prompt = format!("Question {} of {}. Your answer.", n(g, "asked"), n(g, "max"));
                c.buttons = [("Yes", "yes"), ("No", "no"), ("Sort of", "sortof"), ("I don't know", "dunno")]
                    .into_iter().map(|(l, a)| btn(l, json!({ "answer": a }))).collect();
            }
        }
        "twenty" => {
            c.prompt = format!("Question {} of {}. Ask a yes-or-no question, or take a guess.", (n(g, "asked") + 1).min(n(g, "max").max(1)), n(g, "max"));
            c.text = vec![tm("Ask", Field::Text("ask")), tm("Take a guess", Field::Text("guess"))];
            c.placeholder = "Is it bigger than a cat?";
        }
        "hangman" => {
            c.prompt = "Guess a letter, or the whole word.".into();
            c.text = vec![tm("Guess", Field::LetterOrWord)];
            c.placeholder = "A letter or the word";
            c.buttons.push(hint("Hint (costs a life)"));
        }
        "ladder" => {
            c.prompt = "Type the next word: change one letter.".into();
            c.text = vec![tm("Climb", Field::Text("word"))];
            c.placeholder = "Next word";
            c.buttons = vec![hint("Hint"), btn("Back a step", json!({ "back": true }))];
        }
        "letters" => {
            c.prompt = "Type a five-letter word.".into();
            c.text = vec![tm("Try", Field::Text("word"))];
            c.placeholder = "Five letters";
            c.buttons.push(hint("Hint (costs a try)"));
        }
        "story" => {
            let mine = s(g, "whose") == "you";
            c.prompt = if mine { "Your line. Work a die in when you can.".into() } else { "Bob's line.".into() };
            if mine { c.text = vec![tm("Add your line", Field::Text("line"))]; }
            c.placeholder = "And then...";
            c.multiline = true;
            c.buttons.push(btn("Wrap it up", json!({ "end": true })));
        }
        "four" => {
            let mine = s(g, "turn") == "you";
            c.prompt = if mine { "Your move: pick a column.".into() } else { "Bob's move.".into() };
            if mine {
                let top = arr(g, "board").first().cloned().unwrap_or(Value::Null);
                for col in 0..n(g, "cols").max(0) as usize {
                    let full = top.get(col).map(|x| !text_of(x).is_empty()).unwrap_or(false);
                    if !full { c.buttons.push(btn(format!("Column {}", col + 1), json!({ "col": col }))); }
                }
            }
        }
        "fleet" => {
            let mine = s(g, "turn") == "you";
            c.prompt = if mine { "Your shot: name a square on Bob's sea.".into() } else { "Bob's shot.".into() };
            if mine { c.text = vec![tm("Fire", Field::Square)]; }
            c.placeholder = "A square, like B7";
            if !b(g, "fired") { c.buttons.push(btn("Shuffle my fleet", json!({ "shuffle": true }))); }
        }
        "liar" => {
            let mine = s(g, "turn") == "you";
            c.prompt = if mine { "Your bid: how many dice and which face, like 3 5. Or call Bob's bid a lie.".into() } else { "Bob's bid.".into() };
            if mine { c.text = vec![tm("Bid", Field::Bid)]; }
            c.placeholder = "Count and face, like 3 5";
            let bid = g.get("bid").filter(|x| !x.is_null());
            if mine && bid.is_some() && s(g, "bidBy") == "bob" { c.buttons.push(btn("Call it a lie", json!({ "liar": true }))); }
        }
        "trivia" => {
            let q = g.get("question").cloned().unwrap_or(Value::Null);
            if q.is_null() { c.prompt = "Waiting for the next question.".into(); }
            else if b(&q, "answered") { c.prompt = "Answered. Waiting for the others.".into(); }
            else {
                c.prompt = "Pick your answer.".into();
                for (i, ch) in arr(&q, "choices").iter().enumerate().take(4) {
                    let l = ["A", "B", "C", "D"][i];
                    c.buttons.push(btn(format!("{l}  {}", plain(&text_of(ch))), json!({ "answer": l })));
                }
            }
        }
        "chess" => {
            let mine = s(g, "turn") == s(g, "youAre");
            c.prompt = if mine { "Your move, like e4, Nf3 or O-O.".into() } else { "Bob's move.".into() };
            c.text = if mine { vec![tm("Move", Field::Text("move")), tm("Ask about the game", Field::Text("ask"))] } else { vec![tm("Ask about the game", Field::Text("ask"))] };
            c.placeholder = "e4, Nf3, O-O";
            if mine && arr(g, "moves").len() >= 2 { c.buttons.push(btn("Take back", json!({ "undo": true }))); }
            c.buttons.push(btn("Offer a draw", json!({ "draw": true })));
            c.buttons.push(btn("Resign", json!({ "resign": true })));
        }
        "sudoku" => {
            c.prompt = "Type row, column and number, like 3 4 7. A 0 clears the square.".into();
            c.text = vec![tm("Place", Field::Sudoku)];
            c.placeholder = "Row column number";
            c.buttons = vec![hint("Hint"), btn("Hint and fill it in", json!({ "hint": true, "fill": true }))];
        }
        "crossword" => {
            c.prompt = COMING.into();
            c.buttons.push(btn("Check my letters", json!({ "check": true })));
        }
        "grid" => {
            c.prompt = "Type a word you found in the grid.".into();
            c.text = vec![tm("Add", Field::Text("word"))];
            c.placeholder = "A word";
            c.buttons.push(btn("Finish", json!({ "done": true })));
        }
        "noughts" => {
            let mine = !g.get("two").map(Value::is_null).unwrap_or(true) || s(g, "mark") == "X";
            c.prompt = if mine { "Your move: pick a square.".into() } else { "Bob's move.".into() };
            if mine {
                for (i, m) in arr(g, "board").iter().enumerate().take(9) {
                    if text_of(m).is_empty() { c.buttons.push(btn(format!("Square {}", i + 1), json!({ "cell": i }))); }
                }
            }
        }
        "codes" => {
            if s(g, "role") == "make" && b(g, "codeSet") {
                c.prompt = "Bob is breaking your code.".into();
                c.buttons.push(btn("Bob's next try", json!({ "next": true })));
            } else {
                c.prompt = if s(g, "role") == "make" { "Pick your secret code: four colour letters.".into() } else { "Guess the code: four colour letters.".into() };
                c.text = vec![tm(if s(g, "role") == "make" { "Set my code" } else { "Try it" }, Field::Code)];
                c.placeholder = "Like rgby";
            }
        }
        "riddles" => {
            c.prompt = "Your answer to the riddle.".into();
            c.text = vec![tm("Answer", Field::Text("answer"))];
            c.placeholder = "Your answer";
            c.buttons = vec![hint("Hint"), btn("Skip", json!({ "skip": true }))];
        }
        _ => c.prompt = COMING.into(),
    }
    Some(c)
}

/// Turns what you typed into the one move field the brain expects, or says what's wrong with it.
pub fn move_body(field: Field, typed: &str) -> Result<Value, String> {
    let t = typed.trim();
    if t.is_empty() { return Err("Type your move first.".into()); }
    let nums = || t.split(|c: char| !c.is_ascii_digit()).filter(|x| !x.is_empty()).map(|x| x.parse::<i64>().unwrap_or(-1)).collect::<Vec<_>>();
    match field {
        Field::Text(k) => Ok(json!({ k: t })),
        Field::LetterOrWord => {
            if t.chars().count() == 1 { Ok(json!({ "letter": t.to_lowercase() })) } else { Ok(json!({ "word": t })) }
        }
        Field::Square => {
            let sq: String = t.chars().filter(|c| !c.is_whitespace()).collect();
            let mut ch = sq.chars();
            let col = ch.next().map(|c| c.to_ascii_uppercase()).unwrap_or(' ');
            let row: String = ch.collect();
            match (('A'..='J').contains(&col), row.parse::<u32>()) {
                (true, Ok(r)) if (1..=10).contains(&r) => Ok(json!({ "shoot": format!("{col}{r}") })),
                _ => Err("Name a square from A1 to J10, like B7.".into()),
            }
        }
        Field::Bid => match nums()[..] {
            [count, face] if count >= 1 && (1..=6).contains(&face) => Ok(json!({ "count": count, "face": face })),
            _ => Err("Type how many dice and which face, like 3 5.".into()),
        },
        Field::Sudoku => match nums()[..] {
            [r, c, v] if (1..=9).contains(&r) && (1..=9).contains(&c) && (0..=9).contains(&v) => Ok(json!({ "cell": (r - 1) * 9 + (c - 1), "value": v })),
            _ => Err("Type row, column and number, each 1 to 9, like 3 4 7.".into()),
        },
        Field::Code => {
            let code: String = t.chars().filter(|c| c.is_ascii_alphabetic()).collect::<String>().to_lowercase();
            if code.chars().count() == 4 { Ok(json!({ "code": code })) } else { Err("Type four colour letters, like rgby.".into()) }
        }
    }
}

/// The body for Start (or Today's puzzle).
pub fn start_body(kind: &str, level: &str, daily: bool) -> Value {
    let mut o = Map::new();
    o.insert("kind".into(), json!(kind));
    o.insert("daily".into(), json!(daily));
    if !daily { o.insert("level".into(), json!(if level.is_empty() { "normal" } else { level })); }
    if kind == "twenty" { o.insert("role".into(), json!("guess")); }
    Value::Object(o)
}

// ---------- Boards as text ----------

/// What a game shows above its log: monospaced board rows and plain notes. `coming` when the board isn't drawn here.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Board {
    pub rows: Vec<String>,
    pub notes: Vec<String>,
    pub coming: bool,
}

fn plural(k: i64, one: &str, many: &str) -> String { format!("{k} {}", if k == 1 { one } else { many }) }
fn strs(v: &[Value]) -> Vec<String> { v.iter().map(|x| plain(&text_of(x))).collect() }
const FACES: [&str; 7] = ["", "ones", "twos", "threes", "fours", "fives", "sixes"];

pub fn board(g: &Value) -> Board {
    let mut out = Board::default();
    let over = s(g, "status") != "playing";
    let (rows, notes) = (&mut out.rows, &mut out.notes);
    match s(g, "kind") {
        "twenty" => {
            for q in arr(g, "questions") { notes.push(format!("{}  {}", plain(s(q, "q")), plain(s(q, "a")))); }
            if over && !s(g, "secret").is_empty() { notes.push(format!("It was {}.", plain(s(g, "secret")))); }
        }
        "hangman" => {
            rows.push(s(g, "masked").to_uppercase().chars().map(|c| if c == '_' { "_".to_string() } else { c.to_string() }).collect::<Vec<_>>().join(" "));
            let lives = n(g, "lives").max(1);
            notes.push(format!("Shelf: {}. Lives left: {} of {}.", plain(s(g, "shelf")), (lives - n(g, "wrong")).max(0), lives));
            let guessed = strs(arr(g, "guessed"));
            if !guessed.is_empty() { notes.push(format!("Guessed: {}.", guessed.join(", ").to_uppercase())); }
            if !s(g, "word").is_empty() { notes.push(format!("The word was {}.", s(g, "word").to_uppercase())); }
        }
        "ladder" => {
            let steps = strs(arr(g, "steps"));
            rows.push(format!("{}  ->  {}", steps.join(" > ").to_uppercase(), s(g, "end").to_uppercase()));
            let k = steps.len().saturating_sub(1) as i64;
            notes.push(format!("{} so far; the shortest is {}.", plural(k, "step", "steps"), n(g, "shortest")));
            if let Some(p) = g.get("path").and_then(Value::as_array) { notes.push(format!("A shortest way: {}.", strs(p).join(" > ").to_uppercase())); }
        }
        "letters" => {
            for x in arr(g, "guesses") {
                if b(x, "hint") { rows.push("? ? ? ? ?   hint".into()); continue; }
                let w = s(x, "word").to_uppercase();
                let marks: String = s(x, "marks").chars().map(|m| match m { 'g' => '=', 'y' => '~', _ => '.' }).collect();
                rows.push(format!("{}   {}", w.chars().map(String::from).collect::<Vec<_>>().join(" "), marks.chars().map(String::from).collect::<Vec<_>>().join(" ")));
            }
            notes.push(format!("Try {} of {}. = right spot, ~ elsewhere in the word, . not in it.", (arr(g, "guesses").len() as i64 + 1).min(n(g, "max")), n(g, "max")));
            if !s(g, "answer").is_empty() { notes.push(format!("The word was {}.", s(g, "answer").to_uppercase())); }
        }
        "story" => {
            let used = arr(g, "used");
            let dice: Vec<String> = arr(g, "dice").iter().enumerate().map(|(i, d)| {
                let name = d.as_array().and_then(|a| a.get(1)).map(text_of).unwrap_or_else(|| text_of(d));
                let done = used.get(i).and_then(Value::as_bool).unwrap_or(false);
                format!("{}{}", plain(&name), if done { " (in)" } else { "" })
            }).collect();
            if !dice.is_empty() { notes.push(format!("Dice: {}.", dice.join(", "))); }
            notes.push(format!("Round {} of {}.", (n(g, "round") + 1).min(n(g, "max")), n(g, "max")));
            if !s(g, "title").is_empty() { notes.push(format!("Title: {}", plain(s(g, "title")))); }
        }
        "four" => {
            let cols = n(g, "cols").max(0) as usize;
            rows.push((1..=cols).map(|c| c.to_string()).collect::<Vec<_>>().join(" "));
            for r in arr(g, "board") {
                rows.push(r.as_array().map(|r| r.iter().map(|x| match x.as_str() { Some("you") => "Y", Some("bob") => "B", _ => "." }).collect::<Vec<_>>().join(" ")).unwrap_or_default());
            }
            notes.push("Y is yours, B is Bob's.".into());
        }
        "fleet" => {
            let size = n(g, "size").clamp(1, 10) as usize;
            let cells = |v: &Value| -> Vec<i64> { v.as_array().map(|a| a.iter().filter_map(Value::as_i64).collect()).unwrap_or_default() };
            let mine = g.get("mine").cloned().unwrap_or(Value::Null);
            let theirs = g.get("theirs").cloned().unwrap_or(Value::Null);
            let mut left = vec!['.'; size * size];
            for sh in arr(&mine, "ships") { for i in cells(&sh["cells"]) { if let Some(x) = left.get_mut(i as usize) { *x = 'S'; } } }
            for sh in arr(&mine, "shots") { if let Some(x) = left.get_mut(n(sh, "i") as usize) { *x = if b(sh, "hit") { 'X' } else { 'o' }; } }
            let mut right = vec!['.'; size * size];
            for sh in arr(&theirs, "ships") { for i in cells(&sh["cells"]) { if let Some(x) = right.get_mut(i as usize) { *x = 'S'; } } }
            for sh in arr(&theirs, "shots") { if let Some(x) = right.get_mut(n(sh, "i") as usize) { *x = if b(sh, "hit") { 'X' } else { 'o' }; } }
            for i in cells(&theirs["sunk"]) { if let Some(x) = right.get_mut(i as usize) { *x = '#'; } }
            let head: String = "ABCDEFGHIJ".chars().take(size).map(String::from).collect::<Vec<_>>().join(" ");
            rows.push(format!("{:<w$}   {}", "Your sea", "Bob's sea", w = size * 2 + 2));
            rows.push(format!("   {head}      {head}"));
            for r in 0..size {
                let line = |sea: &[char]| sea[r * size..(r + 1) * size].iter().map(char::to_string).collect::<Vec<_>>().join(" ");
                rows.push(format!("{:>2} {}   {:>2} {}", r + 1, line(&left), r + 1, line(&right)));
            }
            notes.push("S ship, X hit, o miss, # sunk.".into());
            let fleet = arr(g, "fleet");
            let left_of = |k: &str| fleet.iter().filter(|f| b(f, k)).count() as i64;
            notes.push(format!("Ships afloat: yours {}, Bob's {}.", left_of("yours"), left_of("mine")));
        }
        "liar" => {
            let dice = |v: &[Value]| v.iter().map(text_of).collect::<Vec<_>>().join(" ");
            notes.push(format!("Your dice: {}.", dice(arr(g, "yours"))));
            match g.get("mine").and_then(Value::as_array) {
                Some(m) => notes.push(format!("Bob's dice: {}.", dice(m))),
                None => notes.push(format!("Bob has {} hidden.", plural(n(g, "mineCount"), "die", "dice"))),
            }
            let wild = if b(g, "wild") { ", ones wild" } else { "" };
            match g.get("bid").filter(|x| !x.is_null()) {
                Some(bid) => notes.push(format!("{} bid: {} {}. {} on the table{wild}.", if s(g, "bidBy") == "you" { "Your" } else { "Bob's" },
                    n(bid, "count"), FACES.get(n(bid, "face") as usize).copied().unwrap_or(""), plural(n(g, "total"), "die", "dice"))),
                None => notes.push(format!("No bid yet. {} on the table{wild}.", plural(n(g, "total"), "die", "dice"))),
            }
        }
        "trivia" => {
            if let Some(q) = g.get("question").filter(|q| !q.is_null()) {
                let shelf = plain(s(q, "shelf"));
                notes.push(format!("Question {} of {}{}.", n(g, "at") + 1, n(g, "of"), if shelf.is_empty() { String::new() } else { format!(", {shelf}") }));
                notes.push(plain(s(q, "q")));
            }
            let players: Vec<String> = arr(g, "players").iter().map(|p| format!("{} {}", if s(p, "id") == "you" { "You".to_string() } else { plain(s(p, "name")) }, n(p, "score"))).collect();
            if !players.is_empty() { notes.push(format!("Scores: {}.", players.join(", "))); }
        }
        "chess" => {
            let sq = arr(g, "board");
            let flip = s(g, "youAre") == "b";
            let files: Vec<char> = if flip { "hgfedcba".chars().collect() } else { "abcdefgh".chars().collect() };
            for k in 0..8 {
                let r = if flip { k } else { 7 - k };
                let line: Vec<String> = (0..8).map(|j| {
                    let f = if flip { 7 - j } else { j };
                    let p = sq.get(r * 8 + f).map(text_of).unwrap_or_default();
                    if p.is_empty() { ".".into() } else { p }
                }).collect();
                rows.push(format!("{} {}", r + 1, line.join(" ")));
            }
            rows.push(format!("  {}", files.iter().map(char::to_string).collect::<Vec<_>>().join(" ")));
            notes.push(format!("You play {}. Capitals are white, small letters black.{}", if flip { "black" } else { "white" }, if b(g, "check") { " Check." } else { "" }));
            let moves = strs(arr(g, "moves"));
            if !moves.is_empty() {
                let pairs: Vec<String> = moves.chunks(2).enumerate().map(|(i, m)| format!("{}. {}", i + 1, m.join(" "))).collect();
                notes.push(pairs.join("  "));
            }
        }
        "sudoku" => {
            let grid = arr(g, "grid");
            let answer = g.get("answer").and_then(Value::as_array);
            for r in 0..9 {
                if r == 3 || r == 6 { rows.push("------+-------+------".into()); }
                let mut line = String::new();
                for c in 0..9 {
                    if c == 3 || c == 6 { line.push_str("| "); }
                    let i = r * 9 + c;
                    let v = grid.get(i).and_then(Value::as_i64).filter(|v| *v > 0).or_else(|| answer.and_then(|a| a.get(i)).and_then(Value::as_i64).filter(|v| *v > 0));
                    line.push_str(&v.map(|v| v.to_string()).unwrap_or_else(|| ".".into()));
                    line.push(' ');
                }
                rows.push(line.trim_end().to_string());
            }
            notes.push(format!("{}. {}, {}.", plain(s(g, "levelName")), plural(n(g, "mistakes"), "slip", "slips"), plural(n(g, "hints"), "hint", "hints")));
        }
        "grid" => {
            let cells = strs(arr(g, "grid"));
            for r in cells.chunks(4) { rows.push(r.iter().map(|c| if c == "qu" { "Qu".to_string() } else { format!("{:<2}", c.to_uppercase()) }).collect::<Vec<_>>().join(" ").trim_end().to_string()); }
            let found = strs(arr(g, "found"));
            notes.push(format!("{} found{}.", found.len(), if found.is_empty() { String::new() } else { format!(": {}", found.join(", ").to_uppercase()) }));
            if let Some(all) = g.get("all").and_then(Value::as_array) { notes.push(format!("Every word: {}.", strs(all).join(", ").to_uppercase())); }
        }
        "noughts" => {
            let bd = strs(arr(g, "board"));
            for r in 0..3 {
                rows.push((0..3).map(|c| { let i = r * 3 + c; bd.get(i).filter(|m| !m.is_empty()).cloned().unwrap_or_else(|| (i + 1).to_string()) }).collect::<Vec<_>>().join(" | "));
            }
            notes.push(format!("{}. Numbers are open squares.", plain(s(g, "levelName"))));
        }
        "codes" => {
            for t in arr(g, "tries") { rows.push(format!("{}   black {}, white {}", s(t, "guess"), n(t, "black"), n(t, "white"))); }
            let colours: Vec<String> = arr(g, "colours").iter().filter_map(|c| c.as_array()).map(|c| format!("{} {}", c.first().map(text_of).unwrap_or_default(), c.get(1).map(text_of).unwrap_or_default())).collect();
            if !colours.is_empty() { notes.push(format!("Colours: {}.", colours.join(", "))); }
            notes.push(format!("Try {} of {}.", arr(g, "tries").len().min(n(g, "max").max(0) as usize), n(g, "max")));
            if !s(g, "code").is_empty() { notes.push(format!("The code: {}.", s(g, "code"))); }
        }
        "riddles" => {
            if !s(g, "riddle").is_empty() { notes.push(plain(s(g, "riddle"))); }
            notes.push(format!("Riddle {} of {}. Guess {} of {}. {} solved.", (n(g, "at") + 1).min(n(g, "of")), n(g, "of"), (n(g, "tries") + 1).min(n(g, "max")), n(g, "max"), n(g, "solved")));
            for r in arr(g, "results") { notes.push(format!("{} {} ({})", plain(s(r, "riddle")), plain(s(r, "answer")), if b(r, "solved") { "solved" } else { "not solved" })); }
        }
        _ => out.coming = true,
    }
    out
}

// ---------- The page's state ----------

/// A brain call to make: the tag names it in `on_reply`.
#[derive(Debug, Clone, PartialEq)]
pub enum Req {
    Get { tag: &'static str, path: &'static str },
    Post { tag: &'static str, path: &'static str, body: Value },
}

#[derive(Debug, Default)]
pub struct State {
    /// The brain's last view of the games (Null until it arrives).
    pub view: Value,
    pub loaded: bool,
    /// Why the view couldn't be fetched.
    pub load_error: String,
    /// The brain's answer to the last action when it said no.
    pub msg: String,
    /// Bob's line as it is written.
    pub live: String,
    /// A loading notice ("Loading the games brain").
    pub announce: String,
    /// What you are typing.
    pub input: String,
    /// The Stop confirmation is open.
    pub stopping: bool,
    /// A start, move, stop or close is on its way.
    pub pending: bool,
    /// The level picked for each game in the lobby.
    pub level: std::collections::HashMap<String, String>,
}

impl State {
    pub fn game(&self) -> &Value { self.view.get("game").unwrap_or(&Value::Null) }
    pub fn busy(&self) -> bool { b(&self.view, "busy") || self.pending }
    pub fn refusal(&self) -> String { plain(s(&self.view, "refusal")) }
    pub fn playing(&self) -> bool { s(self.game(), "status") == "playing" }
    pub fn level_of(&self, kind: &str) -> String { self.level.get(kind).cloned().unwrap_or_else(|| "normal".into()) }

    /// Merges a view (a reply or a state event) into the one held, as Bob's page does.
    pub fn apply(&mut self, v: &Value) {
        let Some(o) = v.as_object() else { return };
        if !self.view.is_object() { self.view = Value::Object(Map::new()); }
        let mine = self.view.as_object_mut().expect("object");
        for (k, x) in o { if k != "type" && k != "ev" { mine.insert(k.clone(), x.clone()); } }
        self.loaded = true;
        self.load_error.clear();
        if !self.playing() { self.stopping = false; }
    }

    /// A brain event. Returns a call to make when the view should be fetched again (the brain came back).
    pub fn on_event(&mut self, ev: &Value) -> Option<Req> {
        match s(ev, "type") {
            "games" => {}
            "quick-connected" => return Some(self.fetch()),
            _ => return None,
        }
        match s(ev, "ev") {
            "state" => { self.apply(ev); self.live.clear(); self.announce.clear(); if !b(ev, "busy") && self.msg.contains("still talking") { self.msg.clear(); } }
            "token" => { self.live.push_str(s(ev, "text")); self.announce.clear(); }
            "announce" => self.announce = plain(s(ev, "text")),
            _ => {}
        }
        None
    }

    /// The answer to a call.
    pub fn on_reply(&mut self, tag: &str, result: Result<Value, String>) {
        if tag == "view" {
            match result { Ok(v) => self.apply(&v), Err(e) => { if !self.loaded { self.load_error = e; } } }
            return;
        }
        self.pending = false;
        match result {
            Ok(v) => { self.apply(&v); self.msg.clear(); if tag == "act" || tag == "start" { self.input.clear(); } }
            Err(e) => self.msg = e,
        }
    }

    pub fn fetch(&self) -> Req { Req::Get { tag: "view", path: "/api/games" } }

    fn post(&mut self, tag: &'static str, path: &'static str, body: Value) -> Req {
        self.pending = true;
        self.stopping = false;
        self.msg.clear();
        self.live.clear();
        Req::Post { tag, path, body }
    }
    pub fn start(&mut self, kind: &str, daily: bool) -> Req {
        let body = start_body(kind, &self.level_of(kind), daily);
        self.input.clear();
        self.post("start", "/api/games/start", body)
    }
    /// A one-press move.
    pub fn act(&mut self, body: Value) -> Req { self.post("act", "/api/games/act", body) }
    /// The typed entry as the given move; on a bad entry, says why and makes no call.
    pub fn send_typed(&mut self, field: Field) -> Option<Req> {
        match move_body(field, &self.input) {
            Ok(body) => Some(self.act(body)),
            Err(e) => { self.msg = e; None }
        }
    }
    pub fn end(&mut self) -> Req { self.post("end", "/api/games/end", json!({})) }
    pub fn close(&mut self) -> Req { self.post("close", "/api/games/close", json!({})) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view() -> Value {
        json!({
            "game": null, "busy": false, "refusal": "",
            "games": {
                "trivia": { "icon": "x", "name": "Trivia night", "what": "Ten questions." },
                "hangman": { "icon": "x", "name": "Hangman", "what": "I pick a word." },
                "zany": { "icon": "\u{1F3B2}", "name": "\u{1F3B2} Zany", "what": "Something new \u{1F600}." },
                "letters": { "icon": "x", "name": "Five letters", "what": "Guess." }
            },
            "levels": { "hard": "Hard", "easy": "Easy", "normal": "Normal" },
            "hasLevel": ["hangman", "letters", "trivia"], "hasDaily": ["letters"],
            "daily": { "letters": { "today": "won", "streak": 3, "best": 5 } },
            "scores": { "hangman": { "played": 4, "won": 3, "lost": 1, "drawn": 0, "best": 2 }, "letters": { "played": 0 } }
        })
    }

    #[test]
    fn lobby_follows_bobs_order_and_reads_levels_and_daily() {
        let l = lobby(&view());
        assert_eq!(l.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["hangman", "letters", "trivia", "zany"]);
        assert!(l[0].has_level && !l[0].has_daily);
        assert!(l[1].has_daily && l[1].today == "won" && l[1].streak == 3 && l[1].best == 5);
        assert_eq!(l[3].name, "Zany", "emoji are dropped from brain text");
        assert_eq!(l[3].about, "Something new .");
        assert!(!l[0].about.contains(" I "), "known games use Lightsmith's own description");
        assert_eq!(levels(&view()).iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["easy", "normal", "hard"]);
        assert_eq!(scoreboard(&view()), vec![("Hangman".to_string(), 4, 3, 1, 0, 2)]);
    }

    #[test]
    fn the_typed_entry_becomes_the_right_single_field() {
        let field_of = |g: Value| controls(&g).unwrap().text.first().map(|t| t.field);
        let g = |kind: &str, extra: Value| { let mut o = json!({ "kind": kind, "status": "playing", "log": [] }); o.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone()); o };
        assert_eq!(field_of(g("twenty", json!({ "role": "guess", "asked": 0, "max": 20 }))), Some(Field::Text("ask")));
        assert_eq!(controls(&g("twenty", json!({ "role": "guess" }))).unwrap().text[1].field, Field::Text("guess"));
        assert_eq!(field_of(g("hangman", json!({}))), Some(Field::LetterOrWord));
        assert_eq!(field_of(g("letters", json!({}))), Some(Field::Text("word")));
        assert_eq!(field_of(g("ladder", json!({}))), Some(Field::Text("word")));
        assert_eq!(field_of(g("riddles", json!({}))), Some(Field::Text("answer")));
        assert_eq!(field_of(g("story", json!({ "whose": "you" }))), Some(Field::Text("line")));
        assert_eq!(field_of(g("story", json!({ "whose": "bob" }))), None, "no typing on Bob's line");
        assert_eq!(field_of(g("chess", json!({ "turn": "w", "youAre": "w" }))), Some(Field::Text("move")));
        assert_eq!(field_of(g("fleet", json!({ "turn": "you" }))), Some(Field::Square));

        assert_eq!(move_body(Field::LetterOrWord, " E ").unwrap(), json!({ "letter": "e" }));
        assert_eq!(move_body(Field::LetterOrWord, "Otter").unwrap(), json!({ "word": "Otter" }));
        assert_eq!(move_body(Field::Text("ask"), "Is it alive?").unwrap(), json!({ "ask": "Is it alive?" }));
        assert_eq!(move_body(Field::Square, "b 7").unwrap(), json!({ "shoot": "B7" }));
        assert_eq!(move_body(Field::Square, "J10").unwrap(), json!({ "shoot": "J10" }));
        assert!(move_body(Field::Square, "K1").is_err());
        assert_eq!(move_body(Field::Bid, "3 5").unwrap(), json!({ "count": 3, "face": 5 }));
        assert!(move_body(Field::Bid, "3 9").is_err());
        assert_eq!(move_body(Field::Sudoku, "3,4,7").unwrap(), json!({ "cell": 21, "value": 7 }));
        assert_eq!(move_body(Field::Code, "R G B Y").unwrap(), json!({ "code": "rgby" }));
        assert!(move_body(Field::Text("word"), "   ").is_err());
    }

    #[test]
    fn one_press_moves_carry_the_brains_fields() {
        let g = json!({ "kind": "twenty", "status": "playing", "role": "think", "asked": 3, "max": 20, "guessing": false });
        let c = controls(&g).unwrap();
        assert!(c.text.is_empty());
        assert_eq!(c.buttons.iter().map(|b| b.1.clone()).collect::<Vec<_>>(), vec![json!({"answer":"yes"}), json!({"answer":"no"}), json!({"answer":"sortof"}), json!({"answer":"dunno"})]);
        let g = json!({ "kind": "twenty", "status": "playing", "role": "think", "guessing": true, "pendingGuess": "a cat" });
        assert_eq!(controls(&g).unwrap().buttons[1].1, json!({ "right": false }));
        let g = json!({ "kind": "four", "status": "playing", "turn": "you", "cols": 3, "board": [["", "you", ""], ["bob", "you", ""]] });
        assert_eq!(controls(&g).unwrap().buttons.iter().map(|b| b.1.clone()).collect::<Vec<_>>(), vec![json!({"col":0}), json!({"col":2})]);
        let g = json!({ "kind": "trivia", "status": "playing", "question": { "q": "?", "choices": ["a", "b", "c", "d"], "answered": false } });
        assert_eq!(controls(&g).unwrap().buttons[2].1, json!({ "answer": "C" }));
        let g = json!({ "kind": "hangman", "status": "playing", "carry": true });
        assert_eq!(controls(&g).unwrap().buttons, vec![("Carry on".to_string(), json!({ "carry": true }))]);
        let g = json!({ "kind": "letters", "status": "playing" });
        assert!(controls(&g).unwrap().buttons.iter().any(|b| b.1 == json!({ "hint": true })));
        assert!(controls(&json!({ "kind": "letters", "status": "over" })).is_none());
        assert!(controls(&Value::Null).is_none());
    }

    #[test]
    fn events_and_replies_update_the_state() {
        let mut st = State::default();
        assert_eq!(st.fetch(), Req::Get { tag: "view", path: "/api/games" });
        st.on_reply("view", Ok(view()));
        assert!(st.loaded && !st.playing());

        st.level.insert("hangman".into(), "hard".into());
        let r = st.start("hangman", false);
        assert_eq!(r, Req::Post { tag: "start", path: "/api/games/start", body: json!({ "kind": "hangman", "daily": false, "level": "hard" }) });
        assert!(st.busy());
        assert_eq!(st.start("letters", true), Req::Post { tag: "start", path: "/api/games/start", body: json!({ "kind": "letters", "daily": true }) });

        let game = json!({ "id": "a1", "kind": "hangman", "name": "Hangman", "status": "playing", "masked": "c_t", "lives": 7, "wrong": 1, "guessed": ["c", "t", "x"], "shelf": "Animals",
            "log": [{ "who": "app", "text": "Go." }, { "who": "bob", "text": "\u{1F600} Good luck", "hint": true }] });
        st.on_reply("start", Ok(json!({ "game": game, "busy": false })));
        assert!(st.playing() && !st.pending);
        assert_eq!(st.view["games"]["hangman"]["name"], "Hangman", "a reply merges into the view");
        let log = log_lines(st.game());
        assert_eq!(log[0], LogLine { who: String::new(), text: "Go.".into(), tag: "" });
        assert_eq!(log[1], LogLine { who: "Bob".into(), text: "Good luck".into(), tag: "hint" });

        st.on_event(&json!({ "type": "games", "ev": "announce", "text": "Loading the games brain" }));
        assert_eq!(st.announce, "Loading the games brain");
        st.on_event(&json!({ "type": "games", "ev": "token", "text": "Nice " }));
        st.on_event(&json!({ "type": "games", "ev": "token", "text": "try." }));
        assert_eq!(st.live, "Nice try.");
        assert!(st.announce.is_empty());
        assert!(st.on_event(&json!({ "type": "chat", "ev": "token", "text": "other" })).is_none());
        assert_eq!(st.live, "Nice try.", "other pages' events are ignored");

        st.input = "x".into();
        let r = st.send_typed(Field::LetterOrWord).unwrap();
        assert_eq!(r, Req::Post { tag: "act", path: "/api/games/act", body: json!({ "letter": "x" }) });
        st.on_reply("act", Err("Hold on, I'm still talking.".into()));
        assert_eq!(st.msg, "Hold on, I'm still talking.");
        assert_eq!(st.input, "x", "a refused move keeps what you typed");

        st.stopping = true;
        let mut over = st.view.clone();
        over["game"]["status"] = json!("over");
        over["game"]["won"] = json!("bob");
        over["type"] = json!("games");
        over["ev"] = json!("state");
        st.on_event(&over);
        assert!(!st.stopping && st.live.is_empty() && st.msg.is_empty());
        assert!(st.view.get("ev").is_none());
        assert_eq!(result_words(st.game()), "Bob won");
        assert_eq!(st.close(), Req::Post { tag: "close", path: "/api/games/close", body: json!({}) });
        assert_eq!(st.on_event(&json!({ "type": "quick-connected" })), Some(st.fetch()));
    }

    #[test]
    fn a_failed_first_fetch_is_reported_and_a_bad_entry_makes_no_call() {
        let mut st = State::default();
        st.on_reply("view", Err("Can't reach Bob's brain.".into()));
        assert_eq!(st.load_error, "Can't reach Bob's brain.");
        st.input = "Z9".into();
        assert!(st.send_typed(Field::Square).is_none());
        assert!(!st.pending && st.msg.starts_with("Name a square"));
    }

    #[test]
    fn boards_draw_as_text() {
        let b1 = board(&json!({ "kind": "hangman", "status": "playing", "masked": "c_t", "lives": 7, "wrong": 2, "guessed": ["c", "t"], "shelf": "Animals" }));
        assert_eq!(b1.rows, ["C _ T"]);
        assert!(b1.notes[0].contains("Lives left: 5 of 7"));
        let b2 = board(&json!({ "kind": "four", "status": "playing", "cols": 3, "board": [["", "", ""], ["you", "bob", ""]] }));
        assert_eq!(b2.rows, ["1 2 3", ". . .", "Y B ."]);
        let b3 = board(&json!({ "kind": "letters", "status": "playing", "max": 6, "guesses": [{ "word": "crane", "marks": "gyxxg" }] }));
        assert_eq!(b3.rows, ["C R A N E   = ~ . . ="]);
        let b4 = board(&json!({ "kind": "noughts", "status": "playing", "board": ["X", "", "", "", "O", "", "", "", ""], "levelName": "Easy" }));
        assert_eq!(b4.rows[0], "X | 2 | 3");
        let mut cb = vec![json!(""); 64];
        cb[4] = json!("K");
        cb[60] = json!("k");
        let b5 = board(&json!({ "kind": "chess", "status": "playing", "board": cb, "youAre": "w", "moves": ["e4", "e5", "Nf3"] }));
        assert_eq!(b5.rows[0], "8 . . . . k . . .");
        assert_eq!(b5.rows[7], "1 . . . . K . . .");
        assert!(b5.notes[1].starts_with("1. e4 e5  2. Nf3"));
        let fleet = board(&json!({ "kind": "fleet", "status": "playing", "size": 10,
            "mine": { "ships": [{ "cells": [0, 1] }], "shots": [{ "i": 1, "hit": true }, { "i": 2, "hit": false }] },
            "theirs": { "shots": [{ "i": 11, "hit": true }], "sunk": [], "ships": null }, "fleet": [{ "yours": true, "mine": true }] }));
        assert!(fleet.rows[2].starts_with(" 1 S X o"));
        assert!(fleet.rows[3].ends_with(" 2 . X . . . . . . . ."));
        assert!(board(&json!({ "kind": "crossword", "status": "playing" })).coming);
        assert!(board(&json!({ "kind": "nextyear", "status": "playing" })).coming);
        assert_eq!(controls(&json!({ "kind": "nextyear", "status": "playing" })).unwrap().prompt, COMING);
    }

    #[test]
    fn emoji_never_reach_the_screen() {
        assert_eq!(plain("\u{1F3C6} Your point."), "Your point.");
        assert_eq!(plain("Well \u{2764}\u{FE0F} done"), "Well  done");
        assert_eq!(plain("Plain words."), "Plain words.");
    }
}
