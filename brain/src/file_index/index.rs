// The index itself: every name once, in one block of bytes, with a link to its folder. A search reads it in parallel
// and keeps only the best few results.

use super::fuzzy;
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::path::{Path, PathBuf};

/// No folder above: a root's own row.
pub const NONE: u32 = u32::MAX;

#[derive(Debug, Clone, Copy)]
pub struct Entry {
    pub parent: u32,
    name: (u32, u16),
    low: (u32, u16),
    pub dir: bool,
    pub size: u64,
    /// Last changed, milliseconds since 1970 (for a folder: when its list of names last changed).
    pub mtime: i64,
}

/// One walk's result. Roots come first, each a row whose name is its full path.
#[derive(Debug, Default)]
pub struct Index {
    pub roots: Vec<PathBuf>,
    entries: Vec<Entry>,
    names: Vec<u8>,
    lows: Vec<u8>,
    /// When the walk that made it finished, milliseconds since 1970.
    pub built_at: i64,
}

impl Index {
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    pub fn entry(&self, id: u32) -> &Entry {
        &self.entries[id as usize]
    }
    pub fn name(&self, id: u32) -> &str {
        let (o, l) = self.entries[id as usize].name;
        // Names go in as &str, so each stretch is whole UTF-8.
        std::str::from_utf8(&self.names[o as usize..o as usize + l as usize]).unwrap_or("")
    }
    fn low(&self, id: u32) -> &[u8] {
        let (o, l) = self.entries[id as usize].low;
        &self.lows[o as usize..o as usize + l as usize]
    }
    /// The full path of a row.
    pub fn path(&self, id: u32) -> PathBuf {
        let mut parts = Vec::new();
        let mut at = id;
        while at != NONE {
            parts.push(self.name(at));
            at = self.entries[at as usize].parent;
        }
        let mut p = PathBuf::from(parts.pop().unwrap_or(""));
        for part in parts.into_iter().rev() {
            p.push(part);
        }
        p
    }
    /// The rows under each folder, for reusing an older walk (row ids in, per row, the ids of its children).
    pub fn children(&self) -> Vec<Vec<u32>> {
        let mut out = vec![Vec::new(); self.entries.len()];
        for (i, e) in self.entries.iter().enumerate() {
            if e.parent != NONE {
                out[e.parent as usize].push(i as u32);
            }
        }
        out
    }
    pub fn root_id(&self, root: &Path) -> Option<u32> {
        (0..self.entries.len() as u32).find(|&i| self.entries[i as usize].parent == NONE && Path::new(self.name(i)) == root)
    }
    fn depth(&self, id: u32) -> i32 {
        let mut d = 0;
        let mut at = self.entries[id as usize].parent;
        while at != NONE {
            d += 1;
            at = self.entries[at as usize].parent;
        }
        d
    }
}

/// Builds an index row by row.
#[derive(Default)]
pub struct Builder {
    ix: Index,
}

impl Builder {
    pub fn new(roots: Vec<PathBuf>) -> Builder {
        Builder { ix: Index { roots, ..Default::default() } }
    }
    pub fn push(&mut self, parent: u32, name: &str, dir: bool, size: u64, mtime: i64) -> u32 {
        let ix = &mut self.ix;
        let name = &name[..floor_char(name, u16::MAX as usize)];
        let low = name.to_lowercase();
        let low = &low[..floor_char(&low, u16::MAX as usize)];
        let e = Entry { parent, name: (ix.names.len() as u32, name.len() as u16), low: (ix.lows.len() as u32, low.len() as u16), dir, size, mtime };
        ix.names.extend_from_slice(name.as_bytes());
        ix.lows.extend_from_slice(low.as_bytes());
        ix.entries.push(e);
        (ix.entries.len() - 1) as u32
    }
    pub fn len(&self) -> usize {
        self.ix.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.ix.entries.is_empty()
    }
    pub fn set_mtime(&mut self, id: u32, mtime: i64) {
        self.ix.entries[id as usize].mtime = mtime;
    }
    pub fn finish(mut self, built_at: i64) -> Index {
        self.ix.built_at = built_at;
        self.ix.names.shrink_to_fit();
        self.ix.lows.shrink_to_fit();
        self.ix.entries.shrink_to_fit();
        self.ix
    }
}

/// The largest char boundary at or under `max`.
fn floor_char(s: &str, max: usize) -> usize {
    if s.len() <= max {
        return s.len();
    }
    let mut i = max;
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Any,
    File,
    Folder,
}

#[derive(Debug, Clone)]
enum Term {
    /// Letters in order in the name (typos allowed in the second pass).
    Fuzzy(Vec<u8>),
    /// Letters in order in the whole path (the word holds a / or \).
    PathFuzzy(Vec<u8>),
    /// "quoted": these exact letters somewhere in the name.
    Exact(Vec<u8>),
    /// *.ext, a?c: the whole name, wildcards.
    Glob(Vec<u8>),
}

/// What to look for.
#[derive(Debug, Clone)]
pub struct Query {
    terms: Vec<Term>,
    pub kind: Kind,
    pub limit: usize,
    /// Only under this folder (lowercased, / for separators, no trailing /).
    under: Option<String>,
}

fn norm_path(p: &str) -> String {
    let mut s = p.to_lowercase().replace('\\', "/");
    while s.len() > 1 && s.ends_with('/') {
        s.pop();
    }
    s
}

impl Query {
    /// Words in any order; "quotes" for exact letters; * and ? for wildcards; a word with / or \ matches the path.
    pub fn parse(text: &str, kind: Kind, limit: usize, under: Option<&str>) -> Query {
        let mut terms = Vec::new();
        let mut rest = text.trim();
        while !rest.is_empty() {
            if let Some(r) = rest.strip_prefix('"') {
                let (inside, after) = r.split_once('"').unwrap_or((r, ""));
                if !inside.is_empty() {
                    terms.push(Term::Exact(inside.to_lowercase().into_bytes()));
                }
                rest = after.trim_start();
                continue;
            }
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let w = rest[..end].to_lowercase();
            rest = rest[end..].trim_start();
            if w.contains(['*', '?']) {
                terms.push(Term::Glob(w.into_bytes()));
            } else if w.contains(['/', '\\']) {
                terms.push(Term::PathFuzzy(w.replace('\\', "/").into_bytes()));
            } else {
                terms.push(Term::Fuzzy(w.into_bytes()));
            }
        }
        Query { terms, kind, limit: limit.clamp(1, 1000), under: under.map(norm_path).filter(|u| !u.is_empty()) }
    }
    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }
    fn typos_possible(&self) -> bool {
        self.terms.iter().any(|t| matches!(t, Term::Fuzzy(w) if fuzzy::typos_allowed(w.len()) > 0))
    }
}

/// One result: the row and its score.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hit {
    pub id: u32,
    pub score: i32,
}

/// What a search found: the best rows (best first) and how many rows matched in all.
#[derive(Debug, Default)]
pub struct Found {
    pub hits: Vec<Hit>,
    pub matched: usize,
    /// Whether the typo pass was needed.
    pub typos: bool,
}

const DAY_MS: i64 = 86_400_000;

impl Index {
    /// Scores one row; None when a word doesn't match. `typos`: let a word match within a typo or two.
    fn score(&self, id: u32, q: &Query, typos: bool, now: i64) -> Option<i32> {
        let e = &self.entries[id as usize];
        if e.parent == NONE {
            return None;
        }
        match q.kind {
            Kind::File if e.dir => return None,
            Kind::Folder if !e.dir => return None,
            _ => {}
        }
        let low = self.low(id);
        let (o, l) = e.name;
        let orig = &self.names[o as usize..o as usize + l as usize];
        let mut total = 0;
        let mut path: Option<Vec<u8>> = None;
        for t in &q.terms {
            total += match t {
                Term::Fuzzy(w) => match fuzzy::in_order(w, low, orig) {
                    Some(s) => s,
                    None if typos => {
                        let k = fuzzy::typos_allowed(w.len());
                        fuzzy::typo_score(w.len(), fuzzy::edits_within(w, low, k)?)
                    }
                    None => return None,
                },
                Term::Exact(w) => {
                    if !fuzzy::contains(low, w) {
                        return None;
                    }
                    fuzzy::MATCH * w.len() as i32
                }
                Term::Glob(w) => {
                    if !fuzzy::glob(w, low) {
                        return None;
                    }
                    fuzzy::MATCH * 2
                }
                Term::PathFuzzy(w) => {
                    let p = path.get_or_insert_with(|| norm_path(&self.path(id).to_string_lossy()).into_bytes());
                    fuzzy::in_order(w, p, p)? / 2
                }
            };
        }
        if let Some(u) = &q.under {
            let p = path.get_or_insert_with(|| norm_path(&self.path(id).to_string_lossy()).into_bytes());
            if !(p.starts_with(u.as_bytes()) && p.get(u.len()) == Some(&b'/')) {
                return None;
            }
        }
        // Lately changed files a little higher; deep rows a little lower.
        let age = now - e.mtime;
        if !e.dir && (0..7 * DAY_MS).contains(&age) {
            total += 8;
        } else if !e.dir && (0..30 * DAY_MS).contains(&age) {
            total += 4;
        }
        total -= self.depth(id).min(12);
        Some(total)
    }

    /// The best `q.limit` rows that pass `allow` (given the row's full path), best first; ties go to the newer row.
    /// Typos are tried only when the letters-in-order pass finds nothing (one typo in a short word fits many names).
    pub fn search(&self, q: &Query, now: i64, allow: &(dyn Fn(&Path) -> bool + Sync)) -> Found {
        if q.is_empty() || self.entries.is_empty() {
            return Found::default();
        }
        let mut found = self.pass(q, false, now, allow);
        if found.hits.is_empty() && q.typos_possible() {
            let more = self.pass(q, true, now, allow);
            found = Found { hits: more.hits, matched: more.matched, typos: true };
        }
        found
    }

    fn pass(&self, q: &Query, typos: bool, now: i64, allow: &(dyn Fn(&Path) -> bool + Sync)) -> Found {
        let n = self.entries.len();
        let threads = std::thread::available_parallelism().map(|p| p.get()).unwrap_or(4).clamp(1, 16);
        let threads = if n < 50_000 { 1 } else { threads };
        let chunk = n.div_ceil(threads);
        let parts: Vec<(BinaryHeap<Reverse<(i32, i64, u32)>>, usize)> = std::thread::scope(|s| {
            let jobs: Vec<_> = (0..threads)
                .map(|t| {
                    s.spawn(move || {
                        let mut heap = BinaryHeap::new();
                        let mut matched = 0;
                        let lo = t * chunk;
                        let hi = ((t + 1) * chunk).min(n);
                        for id in lo..hi {
                            let id = id as u32;
                            let Some(sc) = self.score(id, q, typos, now) else { continue };
                            if !allow(&self.path(id)) {
                                continue;
                            }
                            matched += 1;
                            let key = (sc, self.entries[id as usize].mtime, id);
                            if heap.len() == q.limit && heap.peek().is_some_and(|Reverse(top)| key <= *top) {
                                continue;
                            }
                            heap.push(Reverse(key));
                            if heap.len() > q.limit {
                                heap.pop();
                            }
                        }
                        (heap, matched)
                    })
                })
                .collect();
            jobs.into_iter().map(|j| j.join().unwrap_or_default()).collect()
        });
        let matched = parts.iter().map(|p| p.1).sum();
        let mut all: Vec<(i32, i64, u32)> = parts.into_iter().flat_map(|p| p.0.into_iter().map(|Reverse(k)| k)).collect();
        all.sort_by(|a, b| b.cmp(a));
        all.truncate(q.limit);
        Found { hits: all.into_iter().map(|(score, _, id)| Hit { id, score }).collect(), matched, typos }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Index {
        let mut b = Builder::new(vec![PathBuf::from("/home/me")]);
        let root = b.push(NONE, "/home/me", true, 0, 0);
        let docs = b.push(root, "Documents", true, 0, 0);
        b.push(docs, "budget_2026.xlsx", false, 2048, 5);
        b.push(docs, "Budget notes.txt", false, 10, 9);
        b.push(docs, "rosebuds.jpg", false, 10, 1);
        let proj = b.push(root, "Projects", true, 0, 0);
        let ls = b.push(proj, "lightsmith", true, 0, 0);
        b.push(ls, "MAP.md", false, 10, 1);
        b.push(proj, "house.blend", false, 10, 1);
        b.finish(100)
    }

    fn names(ix: &Index, q: &str) -> Vec<String> {
        let q = Query::parse(q, Kind::Any, 10, None);
        ix.search(&q, 0, &|_| true).hits.iter().map(|h| ix.name(h.id).to_string()).collect()
    }

    #[test]
    fn paths_are_rebuilt_from_the_folder_links() {
        let ix = sample();
        let id = (0..ix.len() as u32).find(|&i| ix.name(i) == "MAP.md").unwrap();
        assert_eq!(ix.path(id), PathBuf::from("/home/me/Projects/lightsmith/MAP.md"));
        assert_eq!(ix.root_id(Path::new("/home/me")), Some(0));
    }

    #[test]
    fn best_match_first_and_every_word_must_match() {
        let ix = sample();
        let mut top2 = names(&ix, "budget")[..2].to_vec();
        top2.sort();
        assert_eq!(top2, ["Budget notes.txt", "budget_2026.xlsx"], "names that start with the word come before rosebuds");
        assert_eq!(names(&ix, "budget notes"), ["Budget notes.txt"]);
        assert_eq!(names(&ix, "bdgt26"), ["budget_2026.xlsx"]);
        assert!(names(&ix, "zzz").is_empty());
    }

    #[test]
    fn typos_are_tried_when_nothing_matches_in_order() {
        let ix = sample();
        let q = Query::parse("budegt", Kind::Any, 10, None);
        let f = ix.search(&q, 0, &|_| true);
        assert!(f.typos);
        let got: Vec<&str> = f.hits.iter().map(|h| ix.name(h.id)).collect();
        assert!(got.contains(&"budget_2026.xlsx") && got.contains(&"Budget notes.txt"), "{got:?}");
    }

    #[test]
    fn wildcards_quotes_paths_kinds_and_folders() {
        let ix = sample();
        assert_eq!(names(&ix, "*.blend"), ["house.blend"]);
        assert_eq!(names(&ix, "\"notes\""), ["Budget notes.txt"]);
        assert_eq!(names(&ix, "lightsmith/map"), ["MAP.md"]);
        let folders = Query::parse("proj", Kind::Folder, 10, None);
        assert_eq!(ix.search(&folders, 0, &|_| true).hits.iter().map(|h| ix.name(h.id)).collect::<Vec<_>>(), ["Projects"]);
        let under = Query::parse("md", Kind::File, 10, Some("/home/me/Documents/"));
        assert!(ix.search(&under, 0, &|_| true).hits.iter().all(|h| ix.path(h.id).starts_with("/home/me/Documents")));
    }

    #[test]
    fn the_allow_check_drops_rows() {
        let ix = sample();
        let q = Query::parse("budget", Kind::Any, 10, None);
        let f = ix.search(&q, 0, &|p: &Path| !p.to_string_lossy().contains("notes"));
        assert_eq!(f.hits.len(), 1);
    }

    #[test]
    fn the_limit_keeps_the_best() {
        let mut b = Builder::new(vec![PathBuf::from("/r")]);
        let root = b.push(NONE, "/r", true, 0, 0);
        for i in 0..200 {
            b.push(root, &format!("file {i}.txt"), false, 1, i);
        }
        b.push(root, "file.txt", false, 1, 0);
        let ix = b.finish(0);
        let q = Query::parse("file", Kind::Any, 5, None);
        let f = ix.search(&q, 0, &|_| true);
        assert_eq!(f.hits.len(), 5);
        assert_eq!(f.matched, 201);
        assert_eq!(ix.name(f.hits[0].id), "file.txt", "the shortest whole-word name comes first");
    }
}
