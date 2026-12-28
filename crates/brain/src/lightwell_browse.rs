//! Going through Lightwell by hand, for the model (owner, 26 Dec 2026): `lookup` with an `action`, on the tree of
//! lightwell_tree.rs. The words and look are shared with Bob (handoffs 156), since one set of lessons teaches both:
//!
//! - `map`: every pack with its top branches. A short one goes beside each message by itself (`note`).
//! - `browse`: one branch's branches, then its items, `ROWS` a page.
//! - `search`: items by words, in the whole library or inside a branch, `FOUND` a page.
//! - `open`: an item's facts, `FACTS` a page, or an article's opening passage and parts, then one passage a call.
//! - `related`: what is next to an item in its branch, and its links both ways.
//!
//! Every page that isn't the last ends `(More: call again with offset N.)`. A call with only `query` is the lookup by words
//! it always was, and says where what it found leads (`on_from`).
//!
//! The links at the end of an item's first page let a chain be followed: the museum's page names the town that runs it, the
//! town's its county, and the county's the answer. The app's own lookup goes one link and keeps only what matches the
//! question, so it never sees the middle of such a chain. The model does, and may go where it likes: no count ends a walk
//! and nothing it opens is held back (docs/no-hobbles.md). What keeps it on the subject ("by 6 hops you can be on ANY
//! topic", the owner, 8 Dec 2026): links whose own entries have words of the user's question come first, the question is
//! said again every `REMIND` lookups, and from `MANY` on it is told to answer with what it has.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Duration;

use rusqlite::{params, Connection};
use serde_json::Value;

use crate::library::{Hit, Pack};
use crate::lightwell::{key_of, word_set, Row};
use crate::lightwell_tree::{self, At, Branch, Item, Tree, SEP};

/// Rows a page of a branch: 20 reaches an article of Wikipedia's 274,114 in 4 pages where 10 takes 7 (Models, handoffs 156).
const ROWS: usize = 20;
const FOUND: usize = 10;
/// Items named when nothing has all of what was searched for.
const CLOSE: usize = 5;
const FACTS: usize = 8;
/// Parts of an article listed on its first page.
const PARTS: usize = 40;
/// Lookups in a turn between two reminders of the question, and how many are many.
const REMIND: usize = 5;
const MANY: usize = 40;
/// The most of the question said again.
const ASKED: usize = 200;
/// Links at the end of an item's first page.
const LEADS: usize = 5;
/// Links looked at before the best are picked.
const LOOKED_AT: usize = 200;
/// Longest text shown for how a link comes in, and for a source.
const LINE: usize = 140;
/// The end of a line that doesn't hold all the item says.
const CUT: &str = "...";
/// Passages of an article read to see whether it has every word asked for.
const READ_PARTS: usize = 60;
const EXCERPTS: &str = "\n(These are excerpts. Open an item to see all of it.)";
/// Branches of a pack in the map: more for one so big that a hidden subject is a real loss.
const TOPS: usize = 8;
const TOPS_BIG: usize = 20;
const BIG: i64 = 100_000;
/// The most characters of the map that goes beside a message (about 300 tokens).
const MAP_CHARS: usize = 1200;
/// Items of a branch whose facts are read one by one for a search inside it.
const READ_ALL: usize = 3000;
/// How long a message waits for the tree, and a call for it.
const NOTE_WAIT: Duration = Duration::from_millis(300);
const WAIT: Duration = Duration::from_secs(20);

pub const ACTIONS: &[&str] = &["map", "browse", "search", "open", "related"];

/// Where the model has been in one turn.
#[derive(Debug, Default)]
pub struct Trail {
    /// The user's message: links are put in order by it as well as by the model's own words.
    question: String,
    been: HashSet<String>,
    lookups: usize,
}

impl Trail {
    pub fn new(question: &str) -> Trail {
        Trail { question: question.to_string(), ..Trail::default() }
    }

    /// Counts a lookup. What its reply ends with: the question again after some, and after many that it is time to answer.
    pub fn count(&mut self) -> String {
        self.lookups += 1;
        let q = self.question.split_whitespace().collect::<Vec<_>>().join(" ");
        match self.lookups {
            n if n >= MANY => format!("\n(You have looked at {n} places. Answer with what you have, or say what is missing.)"),
            n if n % REMIND == 0 && !q.is_empty() => format!("\n(The question: {})", if q.chars().count() > ASKED { format!("{}...", q.chars().take(ASKED).collect::<String>().trim_end()) } else { q }),
            _ => String::new(),
        }
    }
}

fn words_for(trail: &Trail, query: &str) -> HashSet<String> {
    let small = |w: &String| w.len() <= 2 && w.chars().all(|c| c.is_ascii_digit());
    word_set(&format!("{} {query}", trail.question)).into_iter().filter(|w| !small(w) && !crate::library::is_asking(w)).collect()
}

/// How many words of the question a text has, those of the thing's own name aside.
fn fits(text: &str, name: &str, q: &HashSet<String>) -> usize {
    let own = word_set(name);
    word_set(text).iter().filter(|w| q.contains(*w) && !own.contains(*w)).count()
}

/// Whether a text has a name as it is written: "RADIUS" is not in "the radius of a ball". The first letter may be either
/// case, since a sentence may start with it.
fn names_it(text: &str, name: &str) -> bool {
    let mut rest = name.chars();
    let Some(first) = rest.next() else { return false };
    let rest = rest.as_str();
    let forms: [String; 2] = [first.to_uppercase().chain(rest.chars()).collect(), first.to_lowercase().chain(rest.chars()).collect()];
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let ends = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    forms.iter().any(|f| text.match_indices(f.as_str()).any(|(at, _)| ends(text[..at].chars().next_back()) && ends(text[at + f.len()..].chars().next())))
}

fn cut(line: &str) -> String {
    if line.chars().count() <= LINE { line.to_string() } else { format!("{}...", line.chars().take(LINE).collect::<String>().trim_end()) }
}

fn more(next: usize) -> String {
    format!("\n(More: call again with offset {next}.)")
}

/// The end of a page of `size` rows from `offset`, of `all`.
fn page_end(offset: usize, size: usize, all: usize) -> String {
    if offset + size < all { more(offset + size) } else { String::new() }
}

fn no_more(all: usize) -> String {
    format!("No more (after the first {all}).")
}

// ---------------------------------------------------------------- the call

/// What the model asked for, as leniently as it may have written it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ask {
    action: String,
    path: String,
    query: String,
    offset: usize,
}

impl Ask {
    pub fn of(args: &Value) -> Ask {
        let s = |k: &str| match &args[k] {
            Value::Array(a) => a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(SEP),
            v => v.as_str().unwrap_or("").trim().to_string(),
        };
        let offset = args["offset"].as_f64().or_else(|| args["offset"].as_str()?.trim().parse().ok()).unwrap_or(0.0).max(0.0) as usize;
        let mut a = Ask { action: s("action").to_lowercase(), path: s("path"), query: s("query"), offset };
        // Bob's names for them: an article's part, counted from 1, and an item by its title.
        if let Some(n) = args["part"].as_u64().filter(|_| offset == 0) {
            a.offset = n.saturating_sub(1) as usize;
        }
        if a.path.is_empty() {
            a.path = s("title");
        }
        if !ACTIONS.contains(&a.action.as_str()) {
            a.action = match (a.path.is_empty(), a.query.is_empty()) {
                (false, false) => "search",
                (false, true) => "open",
                (true, false) => "",
                (true, true) => "map",
            }
            .into();
        }
        if a.path.is_empty() && ["browse", "open", "related"].contains(&a.action.as_str()) {
            a.path = std::mem::take(&mut a.query);
        }
        if a.path.is_empty() && a.action != "search" && !a.action.is_empty() || (a.action == "search" && a.query.is_empty() && a.path.is_empty()) {
            a.action = "map".into();
        }
        if a.action == "search" && a.query.is_empty() {
            a.action = "browse".into();
        }
        a
    }

    /// Whether it is a lookup by words, as it always was.
    pub fn plain(&self) -> bool {
        self.action.is_empty()
    }

    /// The call in a few words, for the list of steps and for the line an old reply shrinks to.
    pub fn label(&self) -> String {
        let at = if self.offset > 0 { format!(", offset {}", self.offset) } else { String::new() };
        match self.action.as_str() {
            "" => format!("\"{}\"", self.query),
            "map" => format!("the knowledge map{at}"),
            "search" if self.path.is_empty() => format!("\"{}\"{at}", self.query),
            "search" => format!("\"{}\" in {}{at}", self.query, self.path),
            "related" => format!("what is related to {}{at}", self.path),
            _ => format!("{}{at}", self.path),
        }
    }
}

/// One call with an action.
pub fn run(lib: &Path, cfg: &Value, ask: &Ask, trail: &mut Trail) -> String {
    let said = answer(lib, cfg, ask, trail);
    said + &trail.count()
}

fn answer(lib: &Path, cfg: &Value, ask: &Ask, trail: &mut Trail) -> String {
    let Some(c) = lightwell_tree::ready(lib, WAIT) else {
        return if lightwell_tree::building(lib) { "The library is still being read for browsing, which happens once for each new pack. For now, call lookup with only query.".into() } else { "There is no knowledge pack to browse.".into() };
    };
    let on = |p: &str| crate::library::pack_on(cfg, p);
    let v = View { lib, cfg, tree: Tree { c: &c, on: &on }, db: crate::lightwell::sync(lib).ok() };
    // "Reference facts/Ostmor" and "Reference facts>Ostmor" are the path too, where nothing is called that.
    let mut ask = ask.clone();
    if !ask.path.contains(SEP) && matches!(v.tree.find(&ask.path, true), At::Nothing(_)) {
        let path = ask.path.split(['/', '>']).map(str::trim).collect::<Vec<_>>().join(SEP);
        if path != ask.path && !matches!(v.tree.find(&path, true), At::Nothing(None)) {
            ask.path = path;
        }
    }
    // Said when a path that isn't there still names one thing, which is then shown from where it is.
    let moved = |i: &Item, b: &Branch| {
        let asked: Vec<String> = ask.path.split(SEP.trim()).map(key_of).filter(|p| !p.is_empty()).collect();
        let is: Vec<String> = format!("{}{SEP}{}", v.tree.path(b.b), i.name).split(SEP.trim()).map(key_of).filter(|p| !p.is_empty()).collect();
        // A pack may be called by its id.
        if asked.len() < 2 || asked[1..] == is[1..] { String::new() } else { format!("There is no \"{}\". The nearest to it:\n", ask.path) }
    };
    match ask.action.as_str() {
        "map" => v.map(ask.offset),
        "search" => {
            if ask.path.is_empty() {
                return v.search(&ask.query, None, ask.offset);
            }
            match v.tree.find(&ask.path, false) {
                At::Branch(b) => v.search(&ask.query, Some(b), ask.offset),
                At::Item(i, b) => moved(&i, &b) + &v.open(&i, &b, &ask.query, ask.offset, trail),
                _ => format!("There is no \"{}\", so this is from the whole library.\n{}", ask.path, v.search(&ask.query, None, ask.offset)),
            }
        }
        act => match v.tree.find(&ask.path, act != "browse") {
            At::Branch(b) => v.browse(&b, ask.offset),
            At::Item(i, b) if act == "related" => moved(&i, &b) + &v.related(&i, &b, ask.offset, trail),
            At::Item(i, b) => moved(&i, &b) + &v.open(&i, &b, &ask.query, ask.offset, trail),
            At::Several(items) => {
                let lines: Vec<String> = items.iter().take(FOUND).map(|i| format!("\n- {}", v.tree.item_path(i))).collect();
                format!("{} items are named \"{}\". Open one by its whole path:{}", items.len(), ask.path, lines.concat())
            }
            At::Nothing(near) => {
                // "Lorgul county", where the thing is written "Lorgul": said, not opened as if it were the same.
                let name = ask.path.rsplit(SEP.trim()).next().unwrap_or("").trim();
                let named: Vec<String> = v.said_in(name, 5, &|_, _| true).iter().take(CLOSE).map(|i| format!("\n- {}", v.tree.item_path(i))).collect();
                if !named.is_empty() {
                    return format!("{} \"{}\". Items it names:{}", crate::knowledge::NOTHING, ask.path, named.concat());
                }
                let Some(near) = near else {
                    return format!("{} \"{}\". Copy a path from a reply, or search by words.", crate::knowledge::NOTHING, ask.path);
                };
                format!("There is no \"{}\". The nearest branch to it:\n{}", ask.path, v.browse(&near, 0))
            }
        },
    }
}

/// The map that goes beside a message, "" with no pack on or while the tree is being read.
pub fn note(lib: &Path, cfg: &Value) -> String {
    let Some(c) = lightwell_tree::ready(lib, NOTE_WAIT) else { return String::new() };
    let on = |p: &str| crate::library::pack_on(cfg, p);
    let v = View { lib, cfg, tree: Tree { c: &c, on: &on }, db: None };
    let packs = v.tree.packs();
    if packs.is_empty() {
        return String::new();
    }
    let mut lines = Vec::new();
    // Fewer branches of each pack before any pack is left out.
    for most in [TOPS, 4, 2, 0] {
        lines = packs.iter().map(|p| v.map_line(p, if most == TOPS && p.n > BIG { TOPS_BIG } else { most })).collect::<Vec<_>>();
        if MAP_HEAD.len() + lines.iter().map(|l| l.chars().count() + 1).sum::<usize>() <= MAP_CHARS {
            break;
        }
    }
    let mut out = MAP_HEAD.to_string();
    for (n, l) in lines.iter().enumerate() {
        if out.chars().count() + l.chars().count() > MAP_CHARS {
            out.push_str(&format!("\n- +{} more packs (lookup with action map)", lines.len() - n));
            break;
        }
        out.push_str(&format!("\n{l}"));
    }
    out
}

pub const MAP_HEAD: &str = "Knowledge map (lookup: browse a path, search, open an item):";

/// How a passage that speaks of an item is linked to it.
const NAMES: &str = "names it";
const NAMED: &str = "named here";
/// The heading of links, in every reply.
pub const LINKS: &str = "Links:";

/// A link from an item, or to it.
#[derive(Debug, Clone)]
struct Lead {
    to: Item,
    how: String,
    comes_in: bool,
    fits: usize,
}

struct View<'a> {
    lib: &'a Path,
    cfg: &'a Value,
    tree: Tree<'a>,
    db: Option<Connection>,
}

/// One line of an item's facts: a property with every value it has.
struct Line {
    text: String,
    disputed: bool,
}

/// Facts as lines, a property and scope each: different values from different sources side by side.
fn fact_lines(rows: &[Row]) -> Vec<Line> {
    /// Values on one line, before the property gets another.
    const VALUES: usize = 6;
    let entries: Vec<_> = rows.iter().map(crate::lightwell::entry).collect();
    let differ: HashSet<(String, String)> = crate::library_facts::conflicts(&entries).iter().filter_map(|g| g.first().map(crate::library_facts::key)).collect();
    let mut at: HashMap<(String, String), usize> = HashMap::new();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        let g = *at.entry(crate::library_facts::key(e)).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[g].push(i);
    }
    let mut out = Vec::new();
    for g in groups {
        let disputed = differ.contains(&crate::library_facts::key(&entries[g[0]])) || g.iter().any(|&i| rows[i].disputed);
        let mut seen = HashSet::new();
        let values: Vec<(String, &str)> = g
            .iter()
            .filter(|&&i| seen.insert(crate::library_facts::norm(&entries[i])))
            .map(|&i| (format!("{}{}{}", rows[i].value, if rows[i].unit.is_empty() { String::new() } else { format!(" {}", rows[i].unit) }, crate::passage_quality::low_note(rows[i].quality)), rows[i].source.trim()))
            .collect();
        let first = &rows[g[0]];
        let name = if first.scope.is_empty() { first.property.clone() } else { format!("{} ({})", first.property, first.scope) };
        for some in values.chunks(VALUES) {
            let source = |s: &str| if s.is_empty() { String::new() } else { format!(" ({})", cut(s)) };
            let one = some.iter().all(|v| v.1 == some[0].1);
            let said = if one && !disputed {
                format!("{}{}", some.iter().map(|v| v.0.as_str()).collect::<Vec<_>>().join("; "), source(some[0].1))
            } else {
                some.iter().map(|v| format!("{}{}", v.0, source(v.1))).collect::<Vec<_>>().join(if disputed { " / " } else { "; " })
            };
            out.push(Line { text: format!("{name}: {said}{}", if disputed { " (sources disagree)" } else { "" }), disputed });
        }
    }
    out
}

impl View<'_> {
    fn rows(&self, i: &Item) -> Vec<Row> {
        let find = |c| crate::lightwell::rows_where(c, "thing_key", &crate::lightwell::texts([i.id.clone()])).ok();
        self.db.as_ref().and_then(find).unwrap_or_default().into_iter().filter(|r| r.pack == i.pack).collect()
    }

    fn pack(&self, id: &str) -> Option<Pack> {
        crate::library::packs(self.lib).0.into_iter().find(|p| p.id == id)
    }

    // ------------------------------------------------------------ map and branches

    fn map_line(&self, p: &Branch, most: usize) -> String {
        let tops: Vec<String> = self.tree.branches_in(p.b, 0, most).into_iter().map(|b| b.name).collect();
        let left = p.branches as usize - tops.len();
        let list = match (tops.is_empty(), left) {
            (true, _) => String::new(),
            (_, 0) => format!(": {}", tops.join("; ")),
            _ => format!(": {}; +{left} more", tops.join("; ")),
        };
        format!("- {} ({} things){list}", p.name, p.n)
    }

    fn map(&self, offset: usize) -> String {
        let packs = self.tree.packs();
        if packs.is_empty() {
            return "There is no knowledge pack to browse.".into();
        }
        if offset >= packs.len() {
            return no_more(packs.len());
        }
        let lines: Vec<String> = packs.iter().skip(offset).take(ROWS).map(|p| format!("\n{}", self.map_line(p, if p.n > BIG { TOPS_BIG } else { TOPS }))).collect();
        let still = if lightwell_tree::building(self.lib) { "\n(Other packs are still being read.)" } else { "" };
        format!("{MAP_HEAD}{}{}{still}", lines.concat(), page_end(offset, ROWS, packs.len()))
    }

    fn item_line(&self, i: &Item, name: &str) -> String {
        let summary = if i.summary.is_empty() { String::new() } else { format!(": {}", i.summary) };
        let marks = if i.facts {
            let lines = fact_lines(&self.rows(i));
            let differ = lines.iter().filter(|l| l.disputed).count();
            format!(" ({} fact{}{})", lines.len(), if lines.len() == 1 { "" } else { "s" }, if differ > 0 { format!(", sources disagree on {differ}") } else { String::new() })
        } else {
            String::new()
        };
        format!("\n- {name}{summary}{marks}")
    }

    fn browse(&self, b: &Branch, offset: usize) -> String {
        let (branches, items) = (b.branches as usize, b.items as usize);
        let all = branches + items;
        if offset > 0 && offset >= all {
            return no_more(all);
        }
        let mut out = format!("{} ({} thing{})", self.tree.path(b.b), b.n, if b.n == 1 { "" } else { "s" });
        let some = self.tree.branches_in(b.b, offset, ROWS);
        if !some.is_empty() {
            let which = if some.len() == branches { "Branches:".into() } else { format!("Branches {}-{} of {branches}:", offset + 1, offset + some.len()) };
            out.push_str(&format!("\n{which}"));
            for x in &some {
                let about = if x.about.is_empty() { String::new() } else { format!(": {}", x.about) };
                out.push_str(&format!("\n- {} ({}){about}", x.name, x.n));
            }
        }
        let from = offset.saturating_sub(branches);
        let room = ROWS - some.len();
        let here = if room > 0 { self.tree.items_in(b.b, from, room) } else { Vec::new() };
        if !here.is_empty() {
            out.push_str(&format!("\nItems {}-{} of {items}:", from + 1, from + here.len()));
            for i in &here {
                out.push_str(&self.item_line(i, &i.name));
            }
        }
        out + &page_end(offset, ROWS, all)
    }

    // ------------------------------------------------------------ search

    fn item_of(&self, h: &Hit) -> Option<Item> {
        self.tree.by_id(&h.pack, &key_of(&h.fact.title)).filter(|i| i.facts).or_else(|| self.tree.of_passage(&h.pack, &h.fact.id))
    }

    /// What an item says on a query, for its line in a search: its fact, or the sentence of the passage found, with the
    /// most of the query's words, its own name's aside. Short sentences around it come too, as many as the line holds.
    fn says(&self, i: &Item, found: Option<&Hit>, q: &HashSet<String>) -> String {
        let shares = |t: &str| std::cmp::Reverse((fits(t, &i.name, q), word_set(t).intersection(q).count()));
        if i.facts {
            return fact_lines(&self.rows(i)).into_iter().map(|l| l.text).min_by_key(|l| shares(l)).map(|l| cut(&l)).unwrap_or_default();
        }
        let first = || self.passages(i, &self.parts(i).into_iter().take(1).collect::<Vec<_>>()).pop();
        let text = found.cloned().or_else(first).map(|h| h.fact.text).unwrap_or_default();
        let mut from = 0;
        let mut sentences = Vec::new();
        for (at, c) in text.char_indices() {
            let ends = c == '\n' || (matches!(c, '.' | '?' | '!') && text[at + 1..].starts_with(char::is_whitespace) && !(c == '.' && crate::lightwell::shortens(&text, at)));
            if ends {
                sentences.push(text[from..at + 1].trim());
                from = at + 1;
            }
        }
        sentences.push(text[from..].trim());
        sentences.retain(|s| !s.is_empty());
        let Some(best) = (0..sentences.len()).min_by_key(|&n| shares(sentences[n])) else { return String::new() };
        // "Lorgul is a county of lakes. Its capital is Kelvane.": the half shown alone reads as all there is.
        let (mut a, mut b) = (best, best + 1);
        let long = |a: usize, b: usize| sentences[a..b].iter().map(|s| s.chars().count() + 1).sum::<usize>() > LINE;
        while b < sentences.len() && !long(a, b + 1) {
            b += 1;
        }
        while a > 0 && !long(a - 1, b) {
            a -= 1;
        }
        let part = cut(&sentences[a..b].join(" "));
        let all = a == 0 && b == sentences.len() && self.parts(i).len() < 2;
        if all || part.ends_with(CUT) { part } else { format!("{part} {CUT}") }
    }

    /// The lines of items found, and under them that they are excerpts, if any is: a line that looks whole is taken for
    /// all the item says ("no elevation is given").
    fn lines(&self, some: &[(Item, Option<Hit>)], q: &HashSet<String>) -> String {
        let mut out = String::new();
        let mut excerpt = false;
        for (i, h) in some {
            let said = self.says(i, h.as_ref(), q);
            excerpt |= if i.facts { fact_lines(&self.rows(i)).len() > 1 || said.ends_with(CUT) } else { said.ends_with(CUT) };
            out.push_str(&self.item_line(&Item { summary: said, ..i.clone() }, &self.tree.item_path(i)));
        }
        if excerpt {
            out.push_str(EXCERPTS);
        }
        out
    }

    /// The items a text names whole, in its order: runs of up to `most` words that `ok` lets by, as written and as a name.
    fn said_in(&self, text: &str, most: usize, ok: &dyn Fn(&str, &str) -> bool) -> Vec<Item> {
        let words: Vec<(usize, &str)> = text.split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '-' | '\''))).filter(|w| !w.is_empty()).map(|w| (w.as_ptr() as usize - text.as_ptr() as usize, w)).collect();
        let mut out: Vec<Item> = Vec::new();
        let mut after = 0;
        for i in 0..words.len() {
            for n in (1..=most.min(words.len() - i)).rev().filter(|n| i + n > after) {
                let (end, last) = words[i + n - 1];
                let run = &text[words[i].0..end + last.len()];
                if run.contains(['.', ',', ';', '\n']) || crate::knowledge::words(run).is_empty() || (n == 1 && (run.len() < 3 || crate::library::is_asking(&run.to_lowercase()))) {
                    continue;
                }
                let there: Vec<Item> = self.tree.named(run).into_iter().filter(|i| ok(run, &i.name)).take(2).collect();
                if !there.is_empty() {
                    out.extend(there.into_iter().filter(|t| !out.iter().any(|o| o.i == t.i)).collect::<Vec<_>>());
                    after = i + n;
                    break;
                }
            }
        }
        out
    }

    fn search(&self, query: &str, inside: Option<Branch>, offset: usize) -> String {
        // One more than the page needs, to know whether there is another.
        let want = offset + FOUND + 1;
        let is_in = |i: &Item| inside.as_ref().is_none_or(|b| i.pack == b.pack && (b.parent == 0 || self.tree.is_in(i.i, b.b)));
        let mut seen = HashSet::new();
        let mut out: Vec<(Item, Option<Hit>)> = Vec::new();
        let mut add = |i: Item, h: Option<&Hit>| {
            if is_in(&i) && seen.insert(i.i) {
                out.push((i, h.cloned()));
            }
            out.len()
        };
        for i in self.tree.named(query) {
            add(i, None);
        }
        // The branch's own name counts as said of all that is in it: "protein" in Beef Products is about beef.
        let place = inside.as_ref().map(|b| self.tree.path(b.b)).unwrap_or_default();
        let asked = crate::library::asked(self.lib, self.cfg, query);
        let about = |title: &str, text: &str| asked.fits(&format!("{title} {place}"), text);
        let (hits, loose): (Vec<Hit>, Vec<Hit>) = match &inside {
            Some(b) => crate::library::search_one(self.lib, self.cfg, &b.pack, query, want.max(20) * 10).into_iter().partition(|h| about(&h.fact.title, &h.fact.text)),
            None => (crate::library::search(self.lib, self.cfg, query, want.max(10) * 4), Vec::new()),
        };
        let mut n = 0;
        for h in &hits {
            if n >= want {
                break;
            }
            if let Some(i) = self.item_of(h) {
                n = add(i, Some(h));
            }
        }
        let q: HashSet<String> = word_set(query).into_iter().filter(|w| !crate::library::is_asking(w)).collect();
        // An installed plugin's facts are in the table alone, and a small branch's may be past a big pack's best.
        if let Some(c) = self.db.as_ref().filter(|_| n < want) {
            if let Some(b) = &inside {
                let items = self.tree.below(b.b, READ_ALL + 1);
                if items.len() <= READ_ALL && items.first().is_some_and(|i| i.facts) && !q.is_empty() {
                    let mut score: HashMap<String, usize> = HashMap::new();
                    for some in items.chunks(50) {
                        for r in crate::lightwell::rows_where(c, "thing_key", &crate::lightwell::texts(some.iter().map(|i| i.id.clone()))).unwrap_or_default() {
                            let line = r.line();
                            let s = word_set(&line).intersection(&q).count();
                            if s == 0 || !about(&r.thing, &line) {
                                continue;
                            }
                            let e = score.entry(r.thing_key).or_default();
                            *e = (*e).max(s);
                        }
                    }
                    let mut best: Vec<(usize, Item)> = items.into_iter().filter_map(|i| Some((*score.get(&i.id)?, i))).collect();
                    best.sort_by_key(|(s, i)| (std::cmp::Reverse(*s), i.i));
                    for (_, i) in best {
                        add(i, None);
                    }
                }
            } else {
                for (r, _) in crate::lightwell::facts_for(c, self.tree.on, query, &[], 0, want).unwrap_or_default() {
                    if let Some(i) = self.tree.by_id(&r.pack, &r.thing_key) {
                        add(i, None);
                    }
                }
            }
        }
        // "Dravite glue polnar resin solvent" is also asking what polnar is.
        let named: Vec<Item> = self.said_in(query, 5, &|_, _| true).into_iter().filter(|i| is_in(i)).take(CLOSE).collect();
        if !out.is_empty() {
            // What the words name in full goes first ("Britraeck Cross elevation" isn't asking about Chestunn Cross), after
            // an item that all of them name.
            let whole = |i: &Item| key_of(&i.name) == key_of(query);
            let mut first: Vec<(Item, Option<Hit>)> = out.iter().filter(|(i, _)| whole(i)).cloned().collect();
            for i in named.iter().filter(|i| !whole(i) && asked.is_on(&i.name)) {
                first.push((i.clone(), hits.iter().find(|h| self.item_of(h).is_some_and(|o| o.i == i.i)).cloned()));
            }
            out.retain(|(o, _)| !first.iter().any(|(i, _)| i.i == o.i));
            out.splice(0..0, first);
            out.extend(named.iter().filter(|i| !out.iter().any(|(o, _)| o.i == i.i)).map(|i| (i.clone(), None)).collect::<Vec<_>>());
        }
        let place = if place.is_empty() { place } else { format!(" in {place}") };
        if out.is_empty() && offset == 0 {
            // "Ostmor county capital mayor" is in no one item, and what Ostmor says is the way on. Said to be only near.
            let loose = if inside.is_some() { loose } else { crate::library::search_loose(self.lib, self.cfg, query, CLOSE * 4) };
            let near = self.near(named, &loose, &asked, &is_in);
            if !near.is_empty() {
                return format!("{}{}", near_head(query, &place, self.any_has_all(&near, &q)), self.lines(&near, &q));
            }
        }
        if out.is_empty() {
            return format!("{} \"{query}\"{place}. Try other words, or browse a branch.", crate::knowledge::NOTHING);
        }
        if offset >= out.len() {
            return no_more(out.len());
        }
        let here: Vec<_> = out.iter().skip(offset).take(FOUND).cloned().collect();
        // "Gawan Telescope service interval" finds the telescope, which says nothing of a service interval.
        let pages = format!("{}-{}", offset + 1, offset + here.len());
        let head = match (self.any_has_all(&out[..out.len().min(offset + FOUND)], &q), offset) {
            (true, _) => format!("Found for \"{query}\"{place}, {pages}:"),
            (false, 0) => near_head(query, &place, false),
            (false, _) => format!("Nearest to \"{query}\"{place}, {pages}:"),
        };
        format!("{head}{}{}", self.lines(&here, &q), page_end(offset, FOUND, out.len()))
    }

    /// Whether one of these items has every word asked for, in its place, its facts and their sources, or its text.
    fn any_has_all(&self, some: &[(Item, Option<Hit>)], q: &HashSet<String>) -> bool {
        some.iter().any(|(i, h)| {
            let mut left: HashSet<&String> = q.iter().collect();
            let mut has = |text: &str| {
                let words = word_set(text);
                left.retain(|w| !words.contains(*w));
                left.is_empty()
            };
            if has(&self.tree.item_path(i)) || h.as_ref().is_some_and(|h| has(&format!("{} {} {}", h.fact.title, h.fact.topic, h.fact.text))) {
                return true;
            }
            if i.facts {
                return self.rows(i).iter().any(|r| has(&format!("{} {} {}", r.line(), r.source, r.path)));
            }
            let parts = self.parts(i);
            parts.len() <= READ_PARTS && self.passages(i, &parts).iter().any(|h| has(&format!("{} {} {}", h.fact.title, h.fact.text, h.fact.source)))
        })
    }

    /// The items nearest to words that no one item has all of: the ones the words name, then what a loose search finds,
    /// on a thing they name first.
    fn near(&self, named: Vec<Item>, loose: &[Hit], asked: &crate::library::Asked, is_in: &dyn Fn(&Item) -> bool) -> Vec<(Item, Option<Hit>)> {
        let mut near: Vec<(Item, Option<Hit>)> = named.into_iter().map(|i| { let h = loose.iter().find(|h| self.item_of(h).is_some_and(|o| o.i == i.i)).cloned(); (i, h) }).collect();
        for on_name in [true, false] {
            for h in loose.iter().filter(|h| asked.names(crate::library::own_name(&h.fact.title)) == on_name) {
                if let Some(i) = self.item_of(h).filter(|i| near.len() < CLOSE && is_in(i) && !near.iter().any(|(n, _)| n.i == i.i)) {
                    near.push((i, Some(h.clone())));
                }
            }
        }
        near
    }

    /// For a lookup that is a thing's name and nothing more: how many of its facts the reply (`shown`) had no room for.
    fn more_of(&self, query: &str, shown: &[Row]) -> Option<String> {
        let key = key_of(query);
        let one = |r: &Row| (r.prop_key.clone(), key_of(&r.scope), key_of(&r.value));
        let had: HashSet<_> = shown.iter().filter(|r| r.thing_key == key).map(one).collect();
        let name = shown.iter().find(|r| r.thing_key == key)?.thing.clone();
        let all = crate::lightwell::rows_where(self.db.as_ref()?, "thing_key", &crate::lightwell::texts([key])).ok()?;
        let more = all.iter().filter(|r| (self.tree.on)(&r.pack)).map(one).filter(|r| !had.contains(r)).collect::<HashSet<_>>().len();
        (more > 0).then(|| format!("(+{more} more: open {name})"))
    }

    // ------------------------------------------------------------ one item

    /// An article's passages: how many there are, and their ids.
    fn parts(&self, i: &Item) -> Vec<String> {
        if let Some(p) = self.tree.parts(i) {
            return p;
        }
        let Some(pack) = self.pack(&i.pack) else { return Vec::new() };
        let id = |n: usize| format!("{}-{n}", i.id);
        let there = |s: String| !crate::library::hits_by_id(self.lib, &pack, &[(s, 0.0)]).is_empty();
        if !there(id(0)) {
            return if there(i.id.clone()) { vec![i.id.clone()] } else { Vec::new() };
        }
        // Numbered with none left out, so the last is found by halves.
        let mut past = 1;
        while there(id(past)) {
            past *= 2;
        }
        let mut last = past / 2;
        while past - last > 1 {
            let mid = (past + last) / 2;
            if there(id(mid)) { last = mid } else { past = mid }
        }
        (0..=last).map(id).collect()
    }

    fn passages(&self, i: &Item, ids: &[String]) -> Vec<Hit> {
        let ids: Vec<(String, f32)> = ids.iter().map(|p| (p.clone(), 0.0)).collect();
        self.pack(&i.pack).map(|p| crate::library::hits_by_id(self.lib, &p, &ids)).unwrap_or_default()
    }

    fn open(&self, i: &Item, b: &Branch, query: &str, offset: usize, trail: &mut Trail) -> String {
        trail.been.insert(key_of(&i.name));
        let q = words_for(trail, query);
        let head = format!("{}{SEP}{}", self.tree.path(b.b), i.name);
        let (mut out, rows, passages) = if i.facts {
            let mut rows = self.rows(i);
            let asked: HashSet<String> = word_set(query);
            if !asked.is_empty() {
                rows.sort_by_key(|r| std::cmp::Reverse(fits(&format!("{} {} {}", r.property, r.scope, r.value), &r.thing, &asked)));
            }
            let mut lines = fact_lines(&rows);
            if asked.is_empty() {
                // What sources disagree on is read first, and never cut by a page.
                lines.sort_by_key(|l| !l.disputed);
            }
            if lines.is_empty() {
                return format!("{head} has no facts now.");
            }
            if offset >= lines.len() {
                return no_more(lines.len());
            }
            let here = &lines[offset..(offset + FACTS).min(lines.len())];
            let mut out = format!("{head} ({} fact{}, {}-{})", lines.len(), if lines.len() == 1 { "" } else { "s" }, offset + 1, offset + here.len());
            for l in here {
                out.push_str(&format!("\n- {}", l.text));
            }
            out.push_str(&page_end(offset, FACTS, lines.len()));
            (out, rows, Vec::new())
        } else {
            let ids = self.parts(i);
            if offset > 0 && offset >= ids.len() {
                return no_more(ids.len());
            }
            let first = offset == 0;
            let some = self.passages(i, &ids[offset.min(ids.len())..(offset + if first { PARTS } else { 1 }).min(ids.len())]);
            let Some(h) = some.first() else { return format!("{head} can't be read now.") };
            let named = |h: &Hit| h.fact.title.rsplit(SEP).next().unwrap_or("").split_once(": ").map(|(_, p)| p.trim().to_string()).filter(|p| !p.is_empty());
            let part = if first { format!("{} part{}", ids.len(), if ids.len() == 1 { "" } else { "s" }) } else { format!("part {offset} of {}{}", ids.len() - 1, named(h).map(|n| format!(": {n}")).unwrap_or_default()) };
            let mut out = format!("{head} ({part})\n{}", h.fact.text.trim());
            let mut said: Vec<String> = [("", &h.fact.status), ("read ", &h.fact.date), ("check again ", &h.fact.check_again)].iter().filter(|(_, s)| !s.is_empty()).map(|(w, s)| format!("{w}{s}")).collect();
            if !h.fact.source.is_empty() {
                said.insert(0, h.fact.source.clone());
            }
            if !said.is_empty() {
                out.push_str(&format!("\nSource: {}", said.join(", ")));
            }
            if first && ids.len() > 1 {
                out.push_str("\nParts:");
                let names: Vec<String> = some.iter().skip(1).map(|p| named(p).unwrap_or_else(|| cut(p.fact.text.trim().lines().next().unwrap_or("")))).collect();
                let mut n = 1;
                // "7-11: History", not History five times.
                for run in names.chunk_by(|a, b| a == b) {
                    let last = n + run.len() - 1;
                    out.push_str(&if last > n { format!("\n- {n}-{last}: {}", run[0]) } else { format!("\n- {n}: {}", run[0]) });
                    n = last + 1;
                }
                if ids.len() > PARTS {
                    out.push_str(&format!("\n- +{} more", ids.len() - PARTS));
                }
            }
            out.push_str(&page_end(offset, 1, ids.len()));
            (out, Vec::new(), vec![h.clone()])
        };
        if offset > 0 {
            return out;
        }
        let also: Vec<Item> = self.tree.named(&i.name).into_iter().filter(|o| o.pack != i.pack).collect();
        if !also.is_empty() {
            out.push_str("\nAlso in:");
            for o in also.iter().take(3) {
                out.push_str(&format!("\n- {}", self.tree.item_path(o)));
            }
        }
        let mut leads = self.leads(i, &rows, &passages, &q);
        leads.retain(|l| !trail.been.contains(&key_of(&l.to.name)));
        let all = leads.len();
        // Another pack's things that only happen to name this one ("nile blue" the dye, for the Nile) are left to `related`.
        leads.retain(|l| !l.comes_in || l.fits > 0 || l.to.pack == i.pack);
        leads.truncate(LEADS);
        if !leads.is_empty() {
            out.push_str(&format!("\n{LINKS}"));
        }
        for l in &leads {
            out.push_str(&format!("\n- {} ({})", self.tree.short(&l.to), if l.comes_in && l.how != NAMES { format!("{}: {}", l.how, i.name) } else { l.how.clone() }));
        }
        if all > leads.len() {
            out.push_str(&format!("\n(+{} more: related)", all - leads.len()));
        }
        out
    }

    fn related(&self, i: &Item, b: &Branch, offset: usize, trail: &Trail) -> String {
        const NEXT: usize = 8;
        let mut out = String::new();
        if offset == 0 {
            let at = self.tree.place(b.b, i.i).unwrap_or(0);
            let next: Vec<String> = self.tree.items_in(b.b, at.saturating_sub(NEXT / 2), NEXT + 1).into_iter().filter(|o| o.i != i.i).map(|o| o.name).collect();
            let left = (b.items as usize).saturating_sub(next.len() + 1);
            let path = self.tree.path(b.b);
            out = match (next.is_empty(), left) {
                (true, _) => format!("Nothing is next to {} in {path}.", i.name),
                (_, 0) => format!("Next to {} in {}: {}", i.name, b.name, next.join(", ")),
                _ => format!("Next to {} in {}: {} (+{left} more: browse {path})", i.name, b.name, next.join(", ")),
            };
            let homes: Vec<String> = self.tree.branches_of(i.i).into_iter().filter(|x| *x != b.b).map(|x| self.tree.path(x)).collect();
            if !homes.is_empty() {
                out.push_str(&format!("\nAlso in: {}", homes.join("; ")));
            }
        }
        let q = words_for(trail, "");
        let rows = if i.facts { self.rows(i) } else { Vec::new() };
        let passages = if i.facts { Vec::new() } else { self.passages(i, &self.parts(i).into_iter().take(FACTS).collect::<Vec<_>>()) };
        let leads = self.leads(i, &rows, &passages, &q);
        if offset > 0 && offset >= leads.len() {
            return no_more(leads.len());
        }
        if leads.is_empty() {
            return out + "\nNo links.";
        }
        out.push_str(&format!("\n{LINKS}"));
        for l in leads.iter().skip(offset).take(FOUND) {
            let other = self.tree.short(&l.to);
            out.push_str(&if l.comes_in { format!("\n- {other} -> {} ({})", i.name, l.how) } else { format!("\n- {} -> {other} ({})", i.name, l.how) });
        }
        (out + &page_end(offset, FOUND, leads.len())).trim_start().to_string()
    }

    // ------------------------------------------------------------ links

    /// An item's links both ways, each item once, those that fit the question first.
    fn leads(&self, i: &Item, rows: &[Row], passages: &[Hit], q: &HashSet<String>) -> Vec<Lead> {
        let mut out = self.fact_leads(rows, Some(&key_of(&i.name)), q).unwrap_or_default();
        out.extend(self.told_leads(i, q));
        out.extend(self.passage_leads(passages, q));
        // Passages that name it.
        let own = crate::library::own_name(&i.name);
        let has = |h: &Hit| names_it(&h.fact.text, own);
        for h in crate::library::search_about(self.lib, self.cfg, &i.name, &i.name, 24).iter().filter(|h| has(h)) {
            // "Lion Air is an airline" says nothing of lions, so its own name is left out first.
            if let Some(to) = self.item_of(h).filter(|t| !t.facts && names_it(&h.fact.text.replace(crate::library::own_name(&t.name), " "), own)) {
                out.push(Lead { fits: fits(&h.fact.text, &i.name, q), to, how: NAMES.into(), comes_in: true });
            }
        }
        self.best(out, &HashSet::from([key_of(&i.name)]))
    }

    /// The links an item's pack gives, with their reasons.
    fn told_leads(&self, i: &Item, q: &HashSet<String>) -> Vec<Lead> {
        self.tree.links(i).into_iter().map(|(to, how, comes_in)| Lead { fits: fits(&how, &i.name, q) + fits(&to.summary, &to.name, q), to, how, comes_in }).collect()
    }

    fn best(&self, mut leads: Vec<Lead>, here: &HashSet<String>) -> Vec<Lead> {
        // The reason a pack gives for a link says more than that a name was seen.
        let told = |l: &Lead| l.how != NAMED && l.how != NAMES;
        let mut most: HashMap<i64, usize> = HashMap::new();
        for l in &leads {
            let n = most.entry(l.to.i).or_default();
            *n = (*n).max(l.fits);
        }
        let given: HashSet<i64> = leads.iter().filter(|l| told(l)).map(|l| l.to.i).collect();
        leads.retain(|l| told(l) || !given.contains(&l.to.i));
        for l in &mut leads {
            l.fits = most[&l.to.i];
        }
        // What only has the name in it comes last: for "Lion" that is every airline and football club called after one.
        leads.sort_by_key(|l| (l.how == NAMES, std::cmp::Reverse(l.fits), l.comes_in));
        let mut seen = here.clone();
        leads.retain(|l| {
            // "Mercury (2)" is only another Mercury.
            let name = l.to.name.rsplit_once(" (").filter(|(_, n)| n.strip_suffix(')').is_some_and(|n| n.parse::<u32>().is_ok())).map_or(l.to.name.as_str(), |(a, _)| a);
            let k = key_of(name);
            !k.is_empty() && seen.insert(k)
        });
        leads
    }

    /// Where facts lead: names in their values and their packs' own links. With `to`, a thing's key, also what links to it.
    fn fact_leads(&self, rows: &[Row], to: Option<&str>, q: &HashSet<String>) -> Result<Vec<Lead>, String> {
        let err = |e: rusqlite::Error| e.to_string();
        let Some(c) = &self.db else { return Ok(Vec::new()) };
        let on = self.tree.on;
        // The other end's key, how it is linked, and whether the link comes in.
        let mut how: Vec<(String, String, bool)> = Vec::new();
        let mut by_id = c.prepare("SELECT to_key FROM links WHERE from_id = ?1 LIMIT 50").map_err(err)?;
        for r in rows {
            how.extend(by_id.query_map(params![r.id], |x| x.get::<_, String>(0)).map_err(err)?.flatten().map(|k| (k, r.property.clone(), false)));
        }
        let three = |x: &rusqlite::Row| Ok((x.get::<_, String>(0)?, x.get::<_, String>(1)?, x.get::<_, String>(2)?));
        let mut given = c.prepare("SELECT to_key, why, pack FROM links WHERE from_id IS NULL AND from_key = ?1 LIMIT 50").map_err(err)?;
        for t in rows.iter().map(|r| r.thing_key.as_str()).chain(to).collect::<HashSet<&str>>() {
            how.extend(given.query_map(params![t], three).map_err(err)?.flatten().filter(|x| on(&x.2)).map(|(k, why, _)| (k, why, false)));
        }
        if let Some(to) = to {
            let mut given = c.prepare("SELECT from_key, why, pack FROM links WHERE from_id IS NULL AND to_key = ?1 LIMIT 50").map_err(err)?;
            how.extend(given.query_map(params![to], three).map_err(err)?.flatten().filter(|x| on(&x.2)).map(|(k, why, _)| (k, why, true)));
            let mut coming = c.prepare("SELECT from_id FROM links WHERE from_id IS NOT NULL AND to_key = ?1 LIMIT 300").map_err(err)?;
            let ids: Vec<i64> = coming.query_map(params![to], |x| x.get(0)).map_err(err)?.flatten().collect();
            how.extend(crate::lightwell::rows_where(c, "rowid", &crate::lightwell::ints(ids))?.into_iter().filter(|r| on(&r.pack)).map(|r| (r.thing_key, r.property, true)));
        }
        let mut seen = HashSet::new();
        how.retain(|(k, _, _)| seen.insert(k.clone()));
        how.truncate(LOOKED_AT);
        let far = crate::lightwell::rows_where(c, "thing_key", &crate::lightwell::texts(how.iter().map(|h| h.0.clone())))?;
        let mut by: HashMap<&str, Vec<&Row>> = HashMap::new();
        for r in far.iter().filter(|r| on(&r.pack)) {
            by.entry(&r.thing_key).or_default().push(r);
        }
        let mut out = Vec::new();
        for (k, how, comes_in) in how {
            // Both ends of a link must be in packs that are on.
            let Some(own) = by.get(k.as_str()) else { continue };
            let Some(to) = self.tree.by_id(&own[0].pack, &k) else { continue };
            let best = own.iter().map(|r| fits(&format!("{} {}", r.property, r.value), &r.thing, q)).max().unwrap_or(0);
            out.push(Lead { to, how, comes_in, fits: best });
        }
        Ok(out)
    }

    /// Where passages lead: names in them that another passage is titled with.
    fn passage_leads(&self, passages: &[Hit], q: &HashSet<String>) -> Vec<Lead> {
        let mut out = Vec::new();
        for h in passages {
            // A name with no capital ("quenlib") counts where an item is written just so: Wikipedia's "Town" isn't "town".
            for to in self.said_in(&h.fact.text, 2, &|run, name| run == name && run.starts_with(char::is_lowercase)) {
                out.push(Lead { fits: fits(&to.summary, &to.name, q), to, how: NAMED.into(), comes_in: false });
            }
            for code in crate::library::Whole::new(&h.fact.text).codes() {
                let next = crate::library::on_names(self.lib, self.cfg, std::slice::from_ref(code));
                if let Some((next, to)) = next.first().and_then(|n| Some((n, self.item_of(n)?))) {
                    out.push(Lead { fits: fits(&next.fact.text, &next.fact.title, q), to, how: NAMED.into(), comes_in: false });
                }
            }
            for name in crate::library::titles_in(self.lib, self.cfg, &h.fact.text) {
                // Only what an item is called in full: "nation" isn't "Nation (novel)", which would be wrong more often than right.
                let Some(to) = self.tree.named(&name).into_iter().find(|i| names_it(&name, &i.name)) else { continue };
                let text = if to.facts { to.summary.clone() } else { self.passages(&to, &self.parts(&to).into_iter().take(1).collect::<Vec<_>>()).pop().map(|h| h.fact.text).unwrap_or_default() };
                out.push(Lead { fits: fits(&text, &to.name, q), to, how: NAMED.into(), comes_in: false });
            }
        }
        out
    }
}

/// Lookup replies in the chat memory that stay whole, and how many characters (about 2,000 tokens) the older ones may come
/// to before they all shrink. In one go, since each shrink makes the server read again from that point (handoffs 156, the
/// same in Bob).
const WHOLE: usize = 2;
const OLD: usize = 7000;

/// Older lookup replies shrunk to a line that says what was looked at, once they are long together: a walk through the
/// library would otherwise fill the chat memory. The calls whose replies shrank, which can be made again.
pub fn shrink(msgs: &mut [Value]) -> Vec<Value> {
    let mut calls: HashMap<String, Value> = HashMap::new();
    let mut waiting: std::collections::VecDeque<Value> = Default::default();
    let mut found: Vec<(usize, Value)> = Vec::new();
    for (i, m) in msgs.iter().enumerate() {
        if let Some(c) = m["tool_calls"].as_array().filter(|c| !c.is_empty()) {
            waiting = c.iter().cloned().collect();
            calls.extend(c.iter().filter_map(|c| Some((c["id"].as_str()?.to_string(), c.clone()))));
        } else if m["role"] == "tool" {
            // By its id, else by its place in the round.
            let next = waiting.pop_front();
            let call = m["tool_call_id"].as_str().and_then(|id| calls.get(id).cloned()).or(next);
            if m["tool_name"] == "lookup" {
                found.extend(call.map(|c| (i, c)));
            }
        }
    }
    found.truncate(found.len().saturating_sub(WHOLE));
    let line = |c: &Value| {
        let args = match &c["function"]["arguments"] {
            Value::String(s) => serde_json::from_str(s).unwrap_or(Value::Null),
            a => a.clone(),
        };
        format!("(Looked at {}. The same call shows it again.)", Ask::of(&args).label())
    };
    let size = |i: usize| msgs[i]["content"].as_str().map_or(0, |t| t.chars().count());
    let long: Vec<(usize, String, Value)> = found.into_iter().map(|(i, c)| (i, line(&c), c)).filter(|(i, l, _)| size(*i) > l.chars().count()).collect();
    if long.iter().map(|(i, _, _)| size(*i)).sum::<usize>() <= OLD {
        return Vec::new();
    }
    long.into_iter()
        .map(|(i, line, call)| {
            msgs[i]["content"] = Value::String(line);
            call
        })
        .collect()
}

/// The last lines of a lookup by words: the names in what it found that can be opened. "" when there are none.
pub fn on_from(lib: &Path, cfg: &Value, hits: &[Hit], query: &str, trail: &Trail) -> String {
    let Some(c) = (!hits.is_empty()).then(|| lightwell_tree::ready(lib, Duration::ZERO)).flatten() else { return String::new() };
    let on = |p: &str| crate::library::pack_on(cfg, p);
    let v = View { lib, cfg, tree: Tree { c: &c, on: &on }, db: crate::lightwell::sync(lib).ok() };
    let (facts, passages): (Vec<Hit>, Vec<Hit>) = hits.iter().cloned().partition(crate::lightwell::is_fact);
    let q = words_for(trail, query);
    let ids = facts.iter().filter_map(|h| h.fact.id.strip_prefix("lw")?.parse::<i64>().ok());
    let rows = v.db.as_ref().and_then(|c| crate::lightwell::rows_where(c, "rowid", &crate::lightwell::ints(ids)).ok()).unwrap_or_default();
    let mut leads = v.fact_leads(&rows, None, &q).unwrap_or_default();
    leads.extend(v.passage_leads(&passages, &q));
    for i in passages.iter().filter_map(|h| v.item_of(h)) {
        leads.extend(v.told_leads(&i, &q).into_iter().filter(|l| !l.comes_in));
    }
    let here = facts.iter().map(|h| key_of(&h.fact.title)).chain(passages.iter().map(|h| key_of(crate::library::own_name(&h.fact.title)))).collect();
    let mut leads = v.best(leads, &here);
    leads.retain(|l| !trail.been.contains(&key_of(&l.to.name)));
    leads.truncate(LEADS);
    let mut out: Vec<String> = v.more_of(query, &rows).into_iter().collect();
    if !leads.is_empty() {
        out.push(format!("{LINKS}{}", leads.iter().map(|l| format!("\n- {} ({})", v.tree.short(&l.to), l.how)).collect::<String>()));
    }
    out.join("\n")
}

/// What a lookup by words alone says when nothing fits: the nearest items, as a search says them, and what to do next.
/// "Nothing found" by itself ends the search, though one word less would often have found it.
pub fn nothing(lib: &Path, cfg: &Value, query: &str, web: bool) -> String {
    let query = query.trim();
    let near = nearest(lib, cfg, query);
    let last = if web { "look it up with web_search. If the web has nothing either, say you don't know rather than guess." } else { "say you don't know rather than guess." };
    if near.is_empty() {
        return format!("{} \"{query}\". Try once with fewer words, then {last}", crate::knowledge::NOTHING);
    }
    format!("{near}\n(If one fits, open it. If not, try once with fewer words, then {last})")
}

/// The line above the nearest items. One of them may have every word and still not be about them ("thermostat" in a long
/// text on engines), and then "Nothing has all of" would be untrue.
fn near_head(query: &str, place: &str, has_all: bool) -> String {
    if has_all { format!("Nearest to \"{query}\"{place}:") } else { format!("Nothing has all of \"{query}\"{place}. Nearest:") }
}

fn nearest(lib: &Path, cfg: &Value, query: &str) -> String {
    let Some(c) = lightwell_tree::ready(lib, Duration::ZERO) else { return String::new() };
    let on = |p: &str| crate::library::pack_on(cfg, p);
    let v = View { lib, cfg, tree: Tree { c: &c, on: &on }, db: crate::lightwell::sync(lib).ok() };
    let named: Vec<Item> = v.said_in(query, 5, &|_, _| true).into_iter().take(CLOSE).collect();
    let asked = crate::library::asked(lib, cfg, query);
    let q: HashSet<String> = word_set(query).into_iter().filter(|w| !crate::library::is_asking(w)).collect();
    // One word shared of three or more ("GT" of a car that doesn't exist) is near nothing.
    let short = q.len() < 3;
    let shares = |h: &Hit| short || word_set(&format!("{} {}", h.fact.title, h.fact.text)).intersection(&q).nth(1).is_some();
    let loose: Vec<Hit> = crate::library::search_loose(lib, cfg, query, CLOSE * 4).into_iter().filter(shares).collect();
    let near = v.near(named, &loose, &asked, &|_| true);
    if near.is_empty() { String::new() } else { format!("{}{}", near_head(query, "", v.any_has_all(&near, &q)), v.lines(&near, &q)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library_facts::Entry;
    use serde_json::json;

    fn lib_of(name: &str) -> std::path::PathBuf {
        let lib = std::env::temp_dir().join(format!("lw-browse-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&lib);
        lib
    }

    fn pack(lib: &Path, id: &str, name: &str, lines: Vec<String>) {
        let meta = Pack::from_json(&json!({"id": id, "name": name, "kind": "reference", "built": "2026-12-26"})).unwrap();
        crate::library::build(lib, &meta, lines.into_iter(), "2026-12-26").unwrap();
    }

    fn piece(id: &str, title: &str, text: &str) -> String {
        json!({"id": id, "title": title, "text": text, "source": "Atlas"}).to_string()
    }

    fn put(lib: &Path, id: &str, e: Vec<Entry>, tree: &[Value]) {
        pack(lib, id, id, e.iter().enumerate().map(|(i, e)| piece(&format!("f{i}"), &e.thing, &e.line())).collect());
        std::fs::write(lib.join(id).join("facts.jsonl"), e.iter().map(|e| e.to_json().to_string() + "\n").collect::<String>()).unwrap();
        if !tree.is_empty() {
            std::fs::write(lib.join(id).join(lightwell_tree::TREE_FILE), tree.iter().map(|t| format!("{t}\n")).collect::<String>()).unwrap();
        }
    }

    #[test]
    fn a_line_that_is_only_part_says_so_and_what_the_words_name_goes_first() {
        let lib = lib_of("excerpts");
        let long = "Britraeck Cross is a town on the Osk road. A covered market is held in the old square every week. Two mills and a chapel stand beside the river. The town hall has been repaired twice after floods. Britraeck Cross stands 1,150 m above sea level.";
        let mut v = vec![piece("a", "Britraeck Cross", long), piece("b", "Chestunn Cross", "Chestunn Cross is a town. The elevation of the town of Chestunn Cross is 236 m."), piece("c", "Lorgul", "Lorgul is a county.")];
        v.extend((0..30).map(|n| piece(&format!("f{n}"), &format!("Quay {n}"), "A quay on the river.")));
        pack(&lib, "places", "Places", v);
        let mut t = Trail::default();
        let s = call(&lib, json!({"action": "search", "query": "Britraeck Cross elevation town"}), &mut t);
        let (own, other) = (s.find("Places > Britraeck Cross").unwrap(), s.find("Places > Chestunn Cross").unwrap_or(usize::MAX));
        assert!(own < other, "{s}");
        let line = s.lines().find(|l| l.contains("> Britraeck Cross")).unwrap();
        assert!(line.ends_with("..."), "{s}");
        assert!(s.contains("\n(These are excerpts. Open an item to see all of it.)"), "{s}");
        let s = call(&lib, json!({"action": "search", "query": "Lorgul"}), &mut t);
        assert!(s.contains("Lorgul: Lorgul is a county.") && !s.contains("excerpts") && !s.contains("..."), "all of it is there: {s}");
        // A known thing asked for what it doesn't say, against one that has every word.
        let s = call(&lib, json!({"action": "search", "query": "Britraeck Cross service interval"}), &mut t);
        assert!(s.starts_with("Nothing has all of \"Britraeck Cross service interval\". Nearest:\n- Places > Britraeck Cross: "), "{s}");
        let s = call(&lib, json!({"action": "search", "query": "Britraeck Cross mills sea level"}), &mut t);
        assert!(s.starts_with("Found for \"Britraeck Cross mills sea level\", 1-"), "{s}");
        assert_eq!(near_head("thermostats", " in Cars", true), "Nearest to \"thermostats\" in Cars:");
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn words_that_only_name_the_source_dont_hide_a_fact_and_nothing_found_names_the_nearest() {
        let lib = lib_of("source");
        let e = |thing: &str, p: &str, v: &str, source: &str| Entry { thing: thing.into(), property: p.into(), value: v.into(), source: source.into(), quality: 1.0, ..Entry::default() };
        let army = "Army TM 9-8000, Principles of Automotive Vehicles";
        let mut all = vec![
            e("Engine thermostat ratings", "range", "160 to 210 F", army),
            e("Dravite glue", "colour", "amber", army),
            e("Tervane", "formula", "C4H6", "Atlas"),
            e("Tervane", "average mass", "54 Da", "Atlas"),
            e("Tervane", "kind of", "polnar", "Atlas"),
            e("Tervane hydrochloride", "contains", "Tervane", "Atlas"),
        ];
        all.extend((0..9).map(|n| e("Osk", &format!("count {n}"), &format!("{n}"), "Atlas")));
        // Enough else in the library for a word to be rare in it.
        all.extend((0..60).map(|n| e(&format!("Osk {n} inn"), "army manual", &format!("room {n}, automotive temperature {n}"), "Atlas")));
        let lines = all.iter().enumerate().map(|(i, e)| json!({"id": format!("f{i}"), "title": e.thing, "text": e.line(), "source": e.source}).to_string()).collect();
        pack(&lib, "shop", "Shop", lines);
        std::fs::write(lib.join("shop/facts.jsonl"), all.iter().map(|e| e.to_json().to_string() + "\n").collect::<String>()).unwrap();
        let cfg = json!({});
        let lines = |q: &str| crate::lightwell::search(&lib, &cfg, q, 5).into_iter().map(|h| h.fact.text).collect::<Vec<_>>();
        let found = lines("thermostat rating Army automotive manual vehicles principles");
        assert!(found.first().is_some_and(|t| t.contains("160 to 210")), "{found:?}");
        assert!(!found.iter().any(|t| t.contains("amber")), "the same source alone isn't enough: {found:?}");
        let t = lines("Tervane");
        assert!(t[0].starts_with("Tervane: kind of"), "{t:?}");
        assert!(t.iter().take(3).all(|l| l.starts_with("Tervane:")), "{t:?}");
        // The tree is made on first use.
        call(&lib, json!({"action": "map"}), &mut Trail::default());
        let near = nothing(&lib, &cfg, "Dravite glue harbour melting quayside zebra", false);
        assert!(near.starts_with("Nothing has all of \"Dravite glue harbour melting quayside zebra\". Nearest:\n- "), "{near}");
        let more = |q: &str| on_from(&lib, &cfg, &crate::lightwell::search(&lib, &cfg, q, 5), q, &Trail::default());
        assert!(more("Osk").starts_with("(+1 more: open Osk)"), "{}", more("Osk"));
        assert!(!more("Tervane").contains("more: open"), "all of it is there");
        assert!(near.contains("Dravite glue") && near.ends_with("then say you don't know rather than guess.)"), "{near}");
        assert_eq!(nothing(&lib, &cfg, "zorblatt quasar speed", false), "Nothing found for \"zorblatt quasar speed\". Try once with fewer words, then say you don't know rather than guess.");
        assert!(nothing(&lib, &cfg, "zorblatt quasar speed", true).contains("web_search"));
        let _ = std::fs::remove_dir_all(&lib);
    }

    fn entry(t: &str, p: &str, v: &str, source: &str) -> Entry {
        Entry { thing: t.into(), property: p.into(), value: v.into(), source: source.into(), ..Entry::default() }
    }

    fn facts(lib: &Path, id: &str, of: &[(&str, &str, &str)]) {
        put(lib, id, of.iter().map(|(t, p, v)| entry(t, p, v, "")).collect(), &[]);
    }

    fn call(lib: &Path, args: Value, t: &mut Trail) -> String {
        run(lib, &json!({}), &Ask::of(&args), t)
    }

    /// Elements in branches of their own, 25 metals among them.
    fn chemistry(lib: &Path) {
        let mut e = vec![entry("Iron", "melting point", "1538 C", "Book A"), entry("Iron", "melting point", "1535 C", "Book B")];
        e.extend((0..9).map(|n| entry("Iron", &format!("quality {n}"), &format!("{n}00"), "Book A")));
        e.extend([entry("Iron", "used in", "Steel", "Book A"), entry("Steel", "hardness", "high", "Book A"), entry("Neon", "colour", "red", "Book C"), entry("Stray", "colour", "grey", "Book C")]);
        let mut tree = vec![
            json!({"path": "Elements", "order": 1}),
            json!({"path": "Elements > Metals", "about": "metals and alloys"}),
            json!({"thing": "Iron", "path": "Elements > Metals", "also": ["Materials"], "summary": "a common metal"}),
            json!({"thing": "Steel", "path": "Materials"}),
            json!({"thing": "Neon", "path": "Elements > Gases"}),
            json!({"thing": "Not in the pack", "path": "Elements > Gases"}),
        ];
        for n in 0..25 {
            e.push(entry(&format!("Metal {n:02}"), "number", &n.to_string(), ""));
            tree.push(json!({"thing": format!("Metal {n:02}"), "path": "Elements > Metals"}));
        }
        put(lib, "chem", e, &tree);
    }

    #[test]
    fn the_library_is_gone_through_like_folders() {
        let lib = lib_of("folders");
        chemistry(&lib);
        let t = &mut Trail::default();
        assert_eq!(call(&lib, json!({}), t), format!("{MAP_HEAD}\n- chem (29 things): Elements; Materials; Other"));
        assert_eq!(note(&lib, &json!({})), call(&lib, json!({"action": "map"}), t));
        assert_eq!(note(&lib, &json!({"knowledgePacks": {"chem": false}})), "");
        let b = call(&lib, json!({"action": "browse", "path": "chem > Elements"}), t);
        assert_eq!(b, "chem > Elements (27 things)\nBranches:\n- Metals (26): metals and alloys\n- Gases (1)");
        let b = call(&lib, json!({"action": "browse", "path": "chem > elements > metals"}), t);
        assert!(b.starts_with("chem > Elements > Metals (26 things)\nItems 1-20 of 26:\n- Iron: a common metal (11 facts, sources disagree on 1)\n- Metal 00 (1 fact)") && b.ends_with("- Metal 18 (1 fact)\n(More: call again with offset 20.)"), "{b}");
        let b = call(&lib, json!({"action": "browse", "path": "chem > Elements > Metals", "offset": "20"}), t);
        assert!(b.contains("Items 21-26 of 26:\n- Metal 19") && b.ends_with("- Metal 24 (1 fact)"), "{b}");
        assert_eq!(call(&lib, json!({"action": "browse", "path": "chem > Elements > Metals", "offset": 40}), t), "No more (after the first 26).");
        // A thing the tree leaves out is still reached.
        assert!(call(&lib, json!({"path": "chem > Other"}), t).contains("- Stray (1 fact)"));

        let o = call(&lib, json!({"action": "open", "path": "chem > Materials > Iron"}), t);
        assert!(o.starts_with("chem > Materials > Iron (11 facts, 1-8)\n- melting point: 1538 C (Book A) / 1535 C (Book B) (sources disagree)\n- quality 0: 000 (Book A)"), "{o}");
        assert!(o.contains("(More: call again with offset 8.)\nLinks:\n- Steel (used in)"), "{o}");
        let o = call(&lib, json!({"action": "open", "path": "Iron", "offset": 8}), t);
        assert!(o.starts_with("chem > Elements > Metals > Iron (11 facts, 9-11)") && o.ends_with("- used in: Steel (Book A)"), "{o}");
        assert!(call(&lib, json!({"action": "open", "path": "Iron", "query": "quality 7"}), t).contains("1-8)\n- quality 7: 700"));

        let r = call(&lib, json!({"action": "related", "path": "chem > Elements > Metals > Iron"}), t);
        assert!(r.starts_with("Next to Iron in Metals: Metal 00, ") && r.contains("more: browse chem > Elements > Metals)\nAlso in: chem > Materials\nLinks:\n- Iron -> Steel (used in)"), "{r}");
        assert!(call(&lib, json!({"action": "related", "path": "Steel"}), t).contains("- Iron -> Steel (used in)"));

        let s = call(&lib, json!({"action": "search", "query": "melting point", "path": "chem > Elements > Metals"}), t);
        assert_eq!(s, "Found for \"melting point\" in chem > Elements > Metals, 1-1:\n- chem > Elements > Metals > Iron: melting point: 1538 C (Book A) / 1535 C (Book B) (sources disagree) (11 facts, sources disagree on 1)\n(These are excerpts. Open an item to see all of it.)");
        assert!(call(&lib, json!({"action": "search", "query": "melting point", "path": "chem > Elements > Gases"}), t).starts_with("Nothing found for \"melting point\" in chem > Elements > Gases."));
        assert!(call(&lib, json!({"action": "search", "query": "neon"}), t).contains("1-1:\n- chem > Elements > Gases > Neon: colour: red (Book C)"));
        // Words no one item has all of still find the one it names.
        let s = call(&lib, json!({"action": "search", "query": "neon county capital mayor", "path": "chem"}), t);
        assert!(s.starts_with("Nothing has all of \"neon county capital mayor\" in chem. Nearest:\n- chem > Elements > Gases > Neon: colour"), "{s}");
        assert!(call(&lib, json!({"action": "search", "query": "neon county capital mayor"}), t).contains(":\n- chem > Elements > Gases > Neon: colour: red (Book C)"));
        let s = call(&lib, json!({"action": "search", "query": "number metal", "path": "chem"}), t);
        assert!(s.contains(", 1-10:") && s.ends_with("(More: call again with offset 10.)"), "{s}");

        // A path that isn't there gives the nearest that is.
        let n = call(&lib, json!({"action": "browse", "path": "chem > Elements > Liquids"}), t);
        assert!(n.starts_with("There is no \"chem > Elements > Liquids\". The nearest branch to it:\nchem > Elements (27 things)"), "{n}");
        assert!(call(&lib, json!({"action": "open", "path": "Zirconium"}), t).starts_with(crate::knowledge::NOTHING));
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn an_article_opens_a_passage_at_a_time() {
        let lib = lib_of("article");
        let mut lines = vec![piece("w1-0", "Ostmor", "Ostmor is a town in Lorgul."), piece("w1-1", "Ostmor: History", "It was founded in 1204."), piece("w1-2", "Ostmor: Trade", "It sells glass."), piece("w2-0", "Lorgul", "A county.")];
        lines.push(piece("w3-0", "Ostmor", "Ostmor is also a river."));
        pack(&lib, "wiki", "Wiki", lines);
        std::fs::write(lib.join("wiki").join(lightwell_tree::TREE_FILE), "{\"thing\": \"Ostmor\", \"id\": \"w1\", \"path\": \"Places > Towns\"}\n{\"thing\": \"Lorgul\", \"id\": \"w2\", \"path\": \"Places\"}\n{\"thing\": \"Ostmor\", \"id\": \"w3\", \"path\": \"Rivers\"}\n").unwrap();
        let t = &mut Trail::default();
        let o = call(&lib, json!({"action": "open", "path": "Wiki > Places > Towns > Ostmor"}), t);
        assert_eq!(o, "Wiki > Places > Towns > Ostmor (3 parts)\nOstmor is a town in Lorgul.\nSource: Atlas\nParts:\n- 1: History\n- 2: Trade\n(More: call again with offset 1.)\nLinks:\n- Lorgul (named here)");
        let o = call(&lib, json!({"action": "open", "path": "Wiki > Places > Towns > Ostmor", "offset": 2}), t);
        assert_eq!(o, "Wiki > Places > Towns > Ostmor (part 2 of 2: Trade)\nIt sells glass.\nSource: Atlas");
        assert_eq!(call(&lib, json!({"action": "open", "path": "Wiki > Places > Towns > Ostmor", "offset": 3}), t), "No more (after the first 3).");
        // Two articles of one name are told apart.
        assert!(call(&lib, json!({"action": "browse", "path": "Wiki > Rivers"}), t).ends_with("- Ostmor (2)"));
        assert!(call(&lib, json!({"action": "open", "path": "Wiki > Rivers > Ostmor (2)"}), t).contains("also a river"));
        // Without a tree of its own, the same pack is sorted by what its titles say.
        std::fs::remove_file(lib.join("wiki").join(lightwell_tree::TREE_FILE)).unwrap();
        assert!(call(&lib, json!({"action": "browse", "path": "Wiki"}), t).contains("Items 1-3 of 3:\n- Lorgul\n- Ostmor\n- Ostmor (2)"));
        let o = call(&lib, json!({"action": "open", "path": "Wiki > Ostmor"}), t);
        assert!(o.contains("(3 parts)"), "{o}");
        let _ = std::fs::remove_dir_all(&lib);
    }

    const ASK: &str = "Who is the mayor of the capital of the county that the town running the Thodaen Museum is in?";

    #[test]
    fn a_chain_of_facts_across_packs_is_walked_to_its_end() {
        let lib = lib_of("chain");
        facts(&lib, "museums-facts", &[("Thodaen Museum", "run by", "Ostmor"), ("Thodaen Museum", "opened", "1911"), ("Varsil Museum", "run by", "Fenlor")]);
        facts(&lib, "places-facts", &[("Ostmor", "located in", "Lorgul"), ("Ostmor", "twinned with", "Brimor"), ("Brimor", "industry", "glass"), ("Lorgul", "chief town", "Kelvane"), ("Kelvane", "mayor", "Ada Thosil"), ("Fenlor", "located in", "Rendae")]);
        let mut t = Trail::new(ASK);
        let mut open = |n: &str| call(&lib, json!({"action": "open", "path": n}), &mut t);
        let a = open("Thodaen Museum");
        assert!(a.starts_with("museums-facts > ") && a.contains("\n- run by: Ostmor") && a.contains("\nLinks:\n- Ostmor (run by)"), "{a}");
        let b = open("Ostmor");
        assert!(b.contains("- Lorgul (located in)") && !b.contains("- Thodaen Museum"), "{b}");
        let c = open("lorgul");
        assert!(c.contains("- Kelvane (chief town)"), "{c}");
        let d = open("Kelvane");
        assert!(d.contains("- mayor: Ada Thosil"), "{d}");
        // Backwards: what names a thing leads to it too.
        assert!(call(&lib, json!({"action": "open", "path": "Kelvane"}), &mut Trail::default()).contains("\nLinks:\n- Lorgul (chief town: Kelvane)"));
        // A pack that is off is neither opened nor offered.
        let off = json!({"knowledgePacks": {"places-facts": false}});
        assert!(!run(&lib, &off, &Ask::of(&json!({"path": "Thodaen Museum"})), &mut Trail::default()).contains("Links:"));
        assert!(run(&lib, &off, &Ask::of(&json!({"path": "Ostmor"})), &mut Trail::default()).starts_with(crate::knowledge::NOTHING));
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn names_without_a_capital_are_linked_and_searched_for() {
        let lib = lib_of("small");
        pack(&lib, "p", "P", vec![piece("a", "Dravite glue", "A wood glue made with the resin polnar."), piece("b", "polnar", "Polnar is made with the solvent tervane."), piece("c", "tervane", "A clear liquid. It boils at 141 C."), piece("d", "Wood", "Trees.")]);
        let t = &mut Trail::default();
        let o = call(&lib, json!({"path": "Dravite glue"}), t);
        assert!(o.ends_with("\nLinks:\n- polnar (named here)"), "{o}");
        let s = call(&lib, json!({"action": "search", "query": "Dravite glue polnar resin solvent"}), t);
        let c = call(&lib, json!({"action": "search", "query": "tervane solvent boil"}), t);
        assert!(c.contains("P > tervane: A clear liquid. It boils at 141 C."), "{c}");
        assert!(s.contains("P > Dravite glue: A wood") && s.contains("P > polnar: Polnar is made"), "{s}");
        for path in ["P/polnar", "P>polnar"] {
            assert!(call(&lib, json!({"action": "open", "path": path}), t).starts_with("P > polnar (1 part)"));
        }
        for path in ["polnar resin", "P > polnar resin"] {
            let o = call(&lib, json!({"action": "open", "path": path}), t);
            assert_eq!(o, format!("{} \"{path}\". Items it names:\n- P > polnar", crate::knowledge::NOTHING));
        }
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn links_keep_their_reason_and_their_capitals() {
        let lib = lib_of("reasons");
        pack(&lib, "p", "P", vec![
            piece("a", "Quentin Briprack", "Quentin Briprack grew up near Triachex Ferry and kept a lion."), piece("b", "Triachex Ferry", "A crossing."),
            piece("c", "RADIUS", "A network protocol from Livingston."), piece("d", "Bohr radius", "The radius of a hydrogen atom."), piece("e", "Dial-up", "Logins went through RADIUS."),
            piece("f", "Lion", "A cat of the Savanna, as big as a Tiger."), piece("g", "Lion Air", "Lion Air is an airline."), piece("h", "Savanna", "Grassland."), piece("i", "Tiger", "A striped cat."), piece("j", "Livingston", "A maker of routers."),
        ]);
        std::fs::write(lib.join("p/links.jsonl"), json!({"from": "Quentin Briprack", "to": "Triachex Ferry", "why": "grew up in"}).to_string() + "\n").unwrap();
        let t = &mut Trail::default();
        let o = call(&lib, json!({"path": "Quentin Briprack"}), t);
        assert!(o.contains("- Triachex Ferry (grew up in)") && !o.contains("Triachex Ferry (named here)"), "{o}");
        let o = call(&lib, json!({"path": "RADIUS"}), t);
        assert!(o.ends_with("\nLinks:\n- Livingston (named here)\n- Dial-up (names it)"), "{o}");
        let o = call(&lib, json!({"path": "Lion"}), t);
        assert!(!o.contains("Lion Air") && o.contains("- Savanna (named here)\n- Tiger (named here)"), "{o}");
        // A place put together wrongly is said to be wrong.
        let o = call(&lib, json!({"action": "browse", "path": "P > Cats > Lion"}), t);
        assert!(o.starts_with("There is no \"P > Cats > Lion\". The nearest to it:\nP > Lion (1 part)"), "{o}");
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn section_headings_are_not_names_and_repeated_ones_are_said_once() {
        let lib = lib_of("headings");
        let lines = vec![
            piece("a-0", "Asymmetry", "Asymmetry is a lack of symmetry."), piece("a-1", "Asymmetry: In physics", "Particles differ."), piece("a-2", "Asymmetry: German", "Words too."),
            piece("b-0", "Gluon", "In physics, a gluon binds quarks. German and Swiss teams saw it at Hamburg near Mercury and Saturn."), piece("b-1", "Gluon: History", "One."), piece("b-2", "Gluon: History", "Two."), piece("b-3", "Gluon: Uses", "Few."),
            piece("c-0", "Hamburg", "A city."), piece("c-1", "Hamburg: Uses", "Trade with Asymmetry."), piece("d-0", "Mercury (planet)", "Hot."), piece("e-0", "Mercury (god)", "Fast."), piece("f-0", "Saturn (planet)", "Rings."),
        ];
        pack(&lib, "w", "W", lines);
        let t = &mut Trail::default();
        let o = call(&lib, json!({"path": "Gluon"}), t);
        assert!(o.contains("Parts:\n- 1-2: History\n- 3: Uses\n"), "{o}");
        assert!(o.ends_with("\nLinks:\n- Hamburg (named here)"), "{o}");
        let o = call(&lib, json!({"path": "Asymmetry"}), t);
        assert!(o.ends_with("\nLinks:\n- Hamburg (names it)"), "{o}");
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn a_long_walk_is_never_cut_and_the_question_is_said_again() {
        let lib = lib_of("long");
        let of: Vec<Entry> = (0..45).map(|n| entry(&format!("Stop {n}x"), "next", &format!("Stop {}x", n + 1), "")).collect();
        put(&lib, "chain-facts", of, &[]);
        let mut t = Trail::new("What  comes\nafter?");
        for n in 0..45 {
            let o = call(&lib, json!({"path": format!("Stop {n}x")}), &mut t);
            assert!(o.contains(&format!("- next: Stop {}x", n + 1)), "{o}");
            assert_eq!(o.contains(&format!("\n- Stop {}x (next)", n + 1)), n < 44, "{o}");
            assert_eq!(o.ends_with("\n(The question: What comes after?)"), n < 39 && n % 5 == 4, "{o}");
            assert_eq!(o.ends_with(" places. Answer with what you have, or say what is missing.)"), n >= 39, "{o}");
        }
        assert!(call(&lib, json!({"path": "Stop 3"}), &mut t).starts_with(crate::knowledge::NOTHING), "never the nearest name");
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn a_tree_says_which_passages_an_article_has_and_what_it_links_to() {
        let lib = lib_of("listed");
        pack(&lib, "docs", "Docs", vec![piece("p7", "WAL mode: what it is", "A log."), piece("p9", "WAL mode: limits", "One writer."), piece("p2", "Radius", "Half."), piece("p3", "RADIUS", "A protocol."), piece("p4", "Left out", "Alone.")]);
        std::fs::write(lib.join("docs").join(lightwell_tree::TREE_FILE), "{\"thing\": \"Write-ahead log\", \"path\": \"Storage\", \"passages\": [\"p9\", \"p7\"]}\n{\"thing\": \"RADIUS\", \"path\": \"Nets\"}\n{\"thing\": \"Radius\", \"path\": \"\"}\n{\"path\": \"Radius\"}\n{\"thing\": \"Left_out\", \"path\": \"Radius\"}\n").unwrap();
        std::fs::write(lib.join("docs").join(crate::lightwell::LINKS_FILE), "{\"from\": \"Radius\", \"to\": \"Write-ahead log\", \"why\": \"measured in\"}\n").unwrap();
        let t = &mut Trail::default();
        let o = call(&lib, json!({"action": "open", "title": "Write-ahead log"}), t);
        assert!(o.starts_with("Docs > Storage > Write-ahead log (2 parts)\nOne writer.\nSource: Atlas\nParts:\n- 1: what it is\n") && o.contains("\n- Radius (measured in: Write-ahead log)"), "{o}");
        assert!(call(&lib, json!({"action": "open", "title": "Write-ahead log", "part": 2}), t).contains("(part 1 of 1: what it is)\nA log."));
        assert!(call(&lib, json!({"path": "RADIUS"}), t).starts_with("Docs > Nets > RADIUS (1 part)\nA protocol."));
        // One path for an item and a branch.
        assert!(call(&lib, json!({"action": "open", "path": "Docs > Radius"}), t).contains("\nHalf."));
        assert!(call(&lib, json!({"action": "browse", "path": "Docs > Radius"}), t).ends_with("- Left out"));
        assert!(call(&lib, json!({"action": "related", "path": "Radius"}), &mut Trail::default()).contains("- Radius -> Write-ahead log (measured in)"));
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn a_lookup_by_words_says_where_its_passages_lead() {
        let lib = lib_of("pages");
        pack(&lib, "pages", "pages", vec![
            piece("m", "Thodaen Museum", "The Thodaen Museum was drawn by Fen Aldrik. It is run by the town of Ostmor."),
            piece("a", "Fen Aldrik", "An architect who liked cats."),
            piece("t", "Ostmor", "A town in the county of Lorgul."),
            piece("c", "Lorgul", "A county whose capital is Kelvane."),
            piece("k", "Kelvane", "The mayor of Kelvane is Ada Thosil."),
        ]);
        lightwell_tree::ready(&lib, WAIT).unwrap();
        let mut t = Trail::new(ASK);
        let hits = crate::lightwell::search(&lib, &json!({}), "Thodaen Museum", 5);
        let on = on_from(&lib, &json!({}), &hits, "Thodaen Museum", &t);
        // What the question is about comes first.
        assert!(on.starts_with("Links:\n- Ostmor (named here)\n- Fen Aldrik"), "{on}");
        let b = call(&lib, json!({"path": "Ostmor"}), &mut t);
        assert!(b.contains("A town in the county of Lorgul") && b.contains("- Lorgul (named here)"), "{b}");
        assert!(call(&lib, json!({"path": "Lorgul"}), &mut t).contains("- Kelvane (named here)"));
        assert!(call(&lib, json!({"path": "Kelvane"}), &mut t).contains("Ada Thosil"));
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn the_map_beside_a_message_stays_small() {
        let lib = lib_of("map");
        for p in 0..30 {
            let e: Vec<Entry> = (0..12).map(|n| entry(&format!("Thing {n}"), "p", "v", "")).collect();
            let tree: Vec<Value> = (0..12).map(|n| json!({"thing": format!("Thing {n}"), "path": format!("A branch with a long name {n}")})).collect();
            put(&lib, &format!("a-pack-with-a-long-enough-name-{p:02}"), e, &tree);
        }
        lightwell_tree::ready(&lib, WAIT).unwrap();
        let n = note(&lib, &json!({}));
        assert!(n.chars().count() <= MAP_CHARS + 60 && n.contains(" more packs (lookup with action map)"), "{n}");
        let t = &mut Trail::default();
        assert!(call(&lib, json!({}), t).ends_with("(More: call again with offset 20.)"));
        assert_eq!(call(&lib, json!({"offset": 20}), t).lines().count(), 11);
        assert!(call(&lib, json!({"path": "Thing 3"}), t).starts_with("30 items are named \"Thing 3\". Open one by its whole path:\n- a-pack"));
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn a_call_is_read_however_it_is_written() {
        let of = |v: Value| {
            let a = Ask::of(&v);
            (a.action, a.path, a.query, a.offset)
        };
        let is = |a: &str, p: &str, q: &str, o: usize| (a.to_string(), p.to_string(), q.to_string(), o);
        assert_eq!(of(json!({"query": "iron"})), is("", "", "iron", 0));
        assert_eq!(of(json!({"query": "iron", "action": "lookup"})), is("", "", "iron", 0));
        assert_eq!(of(json!({"query": "iron", "path": "A > B"})), is("search", "A > B", "iron", 0));
        assert_eq!(of(json!({"action": "Open", "query": "Iron", "offset": "8"})), is("open", "Iron", "", 8));
        assert_eq!(of(json!({"action": "browse"})), is("map", "", "", 0));
        assert_eq!(of(json!({"action": "search", "path": "A"})), is("browse", "A", "", 0));
        assert_eq!(of(json!({"path": ["A", "B"], "offset": -3})), is("open", "A > B", "", 0));
        assert_eq!(Ask::of(&json!({"action": "browse", "path": "A > B", "offset": 20})).label(), "A > B, offset 20");
    }

    #[test]
    fn old_replies_shrink_together_and_the_newest_stay() {
        let call = |id: &str, name: &str, args: Value| json!({"role": "assistant", "content": "", "tool_calls": [{"id": id, "function": {"name": name, "arguments": args}}]});
        let reply = |id: &str, name: &str, n: usize| json!({"role": "tool", "tool_name": name, "tool_call_id": id, "content": "x".repeat(n)});
        let mut m = vec![json!({"role": "user", "content": "hi"})];
        for (id, args, n) in [("a", json!({"action": "browse", "path": "A > B", "offset": 20}), 4000), ("b", json!("{\"query\": \"iron\"}"), 2900), ("c", json!({"action": "open", "path": "Iron"}), 3000), ("d", json!({"action": "map"}), 10)] {
            m.extend([call(id, "lookup", args), reply(id, "lookup", n)]);
        }
        m.extend([call("e", "read_file", json!({"path": "x"})), reply("e", "read_file", 9000)]);
        assert!(shrink(&mut m).is_empty(), "6,900 characters of old ones still fit");
        m.extend([call("f", "lookup", json!({"query": "steel"})), reply("f", "lookup", 3000)]);
        assert_eq!(shrink(&mut m).len(), 3);
        assert_eq!(m[2]["content"], "(Looked at A > B, offset 20. The same call shows it again.)");
        assert_eq!(m[4]["content"], "(Looked at \"iron\". The same call shows it again.)");
        assert_eq!(m[6]["content"], "(Looked at Iron. The same call shows it again.)");
        assert_eq!([8, 10, 12].map(|i: usize| m[i]["content"].as_str().unwrap().len()), [10, 9000, 3000]);
        assert!(shrink(&mut m).is_empty(), "a line isn't shrunk again");
    }

    #[test]
    fn the_tool_offers_the_actions_only_with_a_library() {
        use crate::agent::{run_tools, tools, Can, Env, Os};
        let dir = lib_of("tool");
        let home = crate::home::Home { config_file: dir.join("config.json"), agent_dir: dir.clone(), inn_dir: dir.join("inn"), data_dir: dir.join("inn/bob") };
        let lib = crate::library::dir(&home);
        facts(&lib, "places-facts", &[("Ostmor", "located in", "Lorgul"), ("Lorgul", "chief town", "Kelvane")]);
        lightwell_tree::ready(&lib, WAIT).unwrap();
        let env = |cfg: Value| Env { cfg, home: home.clone(), os: Os::Linux, home_dir: String::new(), ram_total: 0, ram_free: 0, can: Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: None };
        let e = env(json!({}));
        let t = tools::lookup_tool(&e).unwrap();
        assert_eq!(t["function"]["parameters"]["properties"]["action"]["enum"], json!(ACTIONS));
        assert!(tools::lookup_tool(&env(json!({ "knowledgeLookup": false }))).is_none());
        let trail = std::sync::Mutex::new(Trail::new("What is the chief town of where Ostmor is located?"));
        let c = run_tools::Ctx { env: &e, today: String::new(), now: 0, web: None, emit: None, notes_project: String::new(), session: String::new(), trail: Some(&trail) };
        let call = |args: Value| run_tools::run(&c, "lookup", &args).unwrap().unwrap();
        let a = call(json!({ "query": "Ostmor" }));
        assert!(a.contains("Ostmor: located in = Lorgul") && a.contains("\nLinks:\n- Lorgul (located in)"), "{a}");
        assert!(call(json!({ "action": "open", "path": "Lorgul" })).contains("- chief town: Kelvane"));
        // Where to look is no part of what about.
        assert_eq!(crate::lightwell::about_message(&lib, &json!({}), "Look up Lorgul in Lightwell and tell me its chief town.").len(), 1);
        assert_eq!(run_tools::summary("lookup", &json!({ "action": "open", "path": "Lorgul" })).unwrap(), "look up: Lorgul");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
