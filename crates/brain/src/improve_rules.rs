// Whether a change is kept: the numbers behind the self-improvement run (improve_run.rs). The rules and the sums are the
// Models project's (RULES.md and answers.py, version 4, after compare.py in "Different is not worse",
// huggingface.co/spaces/MouseWurX/Different-is-not-worse, section 3.5) and give the same numbers, draw for draw: the test
// below checks them against answers.py's own.

use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};

/// rules.json, version 4 (docs/improve-sets.md).
#[derive(Clone, Debug, PartialEq)]
pub struct Rules {
    /// Practice: how often each question is asked, and the answers an edit must gain in one round.
    pub practice_rounds: u64,
    pub part_net: f64,
    /// The hidden test. Rounds of the weak point's own questions, the luck a win may have, and the luck that ends it early.
    pub aim_rounds: Vec<u64>,
    pub win_p: f64,
    pub stop_p: Vec<f64>,
    /// Rounds of the other kinds, asked only after a win, to look for harm.
    pub other_rounds: Vec<u64>,
    pub lean_p: f64,
    pub rest_p: f64,
    /// The most tokens the new version may take, times the old one's.
    pub max_slower: f64,
    /// Changes tested on a hidden set before it is worn out.
    pub hidden_uses: u64,
    /// More tests a promising change gets, each on questions it hasn't met.
    pub more_tests: usize,
    /// Kept changes after which the present version is compared with the last one proven good.
    pub look_back: usize,
    /// Against the very first version: the luck at which a kind looks behind it, the rounds it then gets, and how far below
    /// it may be.
    pub first_p: f64,
    pub first_rounds: u64,
    pub fell: f64,
    /// The luck at which a kind counts as falling along the kept versions.
    pub trend_p: f64,
    pub needs: Needs,
}

/// How a held change's fix is worked out (improve_needs.rs): the broken questions looked at, how often each trial asks
/// them, the fewest that tell anything, the share a fix must bring back, and by how much it must beat asking again.
#[derive(Clone, Debug, PartialEq)]
pub struct Needs {
    pub questions: usize,
    pub rounds: u64,
    pub min_broken: usize,
    pub brings_back: f64,
    pub over_luck: f64,
}

/// The version of Models' rules this app follows (rules.json). What was kept by another takes today's test first.
pub const VERSION: u64 = 4;

pub fn rules_of(v: &Value) -> Result<Rules, String> {
    if v["version"] != VERSION {
        return Err("rules.json isn't version 4, the one this app follows. The new one comes from the Models project, with a new hidden set.".into());
    }
    let read = || {
        let p = |v: &Value| v.as_f64().filter(|p| (0.0..=1.0).contains(p));
        let rounds = |v: &Value| v.as_u64().filter(|n| (1..=16).contains(n));
        let (a, h, f, n) = (&v["practice"], &v["hidden"], &v["first"], &v["needs"]);
        let many = |v: &Value| v.as_array()?.iter().map(rounds).collect::<Option<Vec<u64>>>().filter(|l| !l.is_empty());
        Some(Rules {
            practice_rounds: rounds(&a["rounds"])?, part_net: a["part_net"].as_f64().filter(|n| *n > 0.0)?,
            aim_rounds: many(&h["aim_rounds"])?, win_p: p(&h["win_p"])?, stop_p: h["stop_p"].as_array()?.iter().map(p).collect::<Option<_>>()?,
            other_rounds: many(&h["other_rounds"])?, lean_p: p(&h["lean_p"])?, rest_p: p(&h["rest_p"])?,
            max_slower: v["max_slower"].as_f64().filter(|x| *x > 0.0)?, hidden_uses: v["hidden_uses"].as_u64()?,
            more_tests: v["more_tests"].as_u64()? as usize, look_back: v["look_back"].as_u64().filter(|n| *n > 0)? as usize,
            first_p: p(&f["luck_p"])?, first_rounds: rounds(&f["more_rounds"])?, fell: p(&f["fell"])?, trend_p: p(&v["trend_p"])?,
            needs: Needs { questions: n["questions"].as_u64().filter(|n| *n > 0)? as usize, rounds: rounds(&n["rounds"])?, min_broken: n["min_broken"].as_u64()? as usize, brings_back: p(&n["brings_back"])?, over_luck: p(&n["over_luck"])? },
        })
    };
    read().ok_or("rules.json isn't as docs/improve-sets.md describes it.".into())
}

/// One question's answers by the old version and the new one: right, asked, tokens.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mark {
    pub q: String,
    pub kind: String,
    /// Questions of one group are one story with other numbers: one piece of evidence.
    pub group: String,
    pub old: [u64; 3],
    pub new: [u64; 3],
}

impl Mark {
    pub fn json(&self) -> Value {
        json!([self.q, self.kind, self.group, self.old, self.new])
    }
    pub fn from(v: &Value) -> Mark {
        let s = |i: usize| v[i].as_str().unwrap_or("").to_string();
        let n = |i: usize| [0, 1, 2].map(|j| v[i][j].as_u64().unwrap_or(0));
        Mark { q: s(0), kind: s(1), group: s(2), old: n(3), new: n(4) }
    }
    fn gain(&self) -> f64 {
        let share = |a: &[u64; 3]| a[0] as f64 / a[1].max(1) as f64;
        share(&self.new) - share(&self.old)
    }
}

/// More rounds of the same questions, or more questions.
fn add(to: &mut Vec<Mark>, more: Vec<Mark>) {
    for m in more {
        match to.iter_mut().find(|t| t.q == m.q) {
            Some(t) => (0..3).for_each(|i| {
                t.old[i] += m.old[i];
                t.new[i] += m.new[i];
            }),
            None => to.push(m),
        }
    }
}

/// Old against new. `change` is the mean gain in a question's share of right answers, `low` to `high` its 95% range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Check {
    pub questions: usize,
    pub groups: usize,
    pub fixed: usize,
    pub broke: usize,
    pub net: f64,
    pub change: f64,
    pub low: f64,
    pub high: f64,
    pub luck: f64,
}

const TIMES: usize = 10_000;

pub fn compare<'m>(marks: impl IntoIterator<Item = &'m Mark>) -> Check {
    compare_gains(marks.into_iter().map(|m| (if m.group.is_empty() { m.q.as_str() } else { m.group.as_str() }, m.gain())))
}
/// The same from each question's group and gain.
fn compare_gains<'m>(gains: impl Iterator<Item = (&'m str, f64)>) -> Check {
    let (mut sums, mut at): (Vec<(f64, usize)>, HashMap<&str, usize>) = Default::default();
    let mut c = Check { questions: 0, groups: 0, fixed: 0, broke: 0, net: 0.0, change: 0.0, low: -1.0, high: 1.0, luck: 1.0 };
    for (group, d) in gains {
        let i = *at.entry(group).or_insert(sums.len());
        if i == sums.len() {
            sums.push((0.0, 0));
        }
        sums[i].0 += d;
        sums[i].1 += 1;
        c.questions += 1;
        c.fixed += usize::from(d > 0.0);
        c.broke += usize::from(d < 0.0);
    }
    if sums.is_empty() {
        return c;
    }
    let mut rng = Twister::new(1);
    c.groups = sums.len();
    c.net = sums.iter().map(|s| s.0).sum();
    c.change = c.net / c.questions as f64;
    let (mut draws, mut as_big) = (Vec::with_capacity(TIMES), 0);
    for _ in 0..TIMES {
        // Draw the questions again, then flip each change's sign.
        let (mut d, mut k) = (0.0, 0);
        for _ in 0..sums.len() {
            let s = sums[(rng.random() * sums.len() as f64) as usize];
            d += s.0;
            k += s.1;
        }
        draws.push(d / k as f64);
        let coin: f64 = sums.iter().map(|s| if rng.random() < 0.5 { s.0 } else { -s.0 }).sum();
        as_big += usize::from(coin.abs() >= c.net.abs() - 1e-9);
    }
    draws.sort_by(f64::total_cmp);
    // Rounding dust is no change.
    let clean = |x: f64| if x.abs() < 1e-12 { 0.0 } else { x };
    (c.low, c.high) = (clean(draws[TIMES * 25 / 1000]), clean(draws[TIMES * 975 / 1000 - 1]));
    c.luck = (as_big + 1) as f64 / (TIMES + 1) as f64;
    c
}

/// The whole range is above 0, and it is unlikely to be luck.
pub fn ahead(c: &Check, max_p: f64) -> bool {
    c.low > 0.0 && c.luck <= max_p
}
pub fn behind(c: &Check, max_p: f64) -> bool {
    c.high < 0.0 && c.luck <= max_p
}
/// The bar for "clearly" where the rules give no other.
pub const CLEAR: f64 = 0.05;

/// What happens to a change: in line to go live, saved until a fix is made on it (it won, but hurt another kind), more
/// questions first, left alone, or only a record.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Tier {
    Active,
    Held,
    Promising,
    #[default]
    Uncertain,
    Worse,
}
impl Tier {
    pub fn name(self) -> &'static str {
        match self {
            Tier::Active => "active",
            Tier::Held => "needs a fix",
            Tier::Promising => "promising",
            Tier::Uncertain => "uncertain",
            Tier::Worse => "clearly worse",
        }
    }
}

/// A test's outcome, with the checks behind it by name, and every answer it rests on.
#[derive(Default)]
pub struct Judged {
    pub tier: Tier,
    /// The kinds a held change hurt, and whether that is against the very first version, not its parent.
    pub hurt: Vec<String>,
    pub slid: bool,
    /// The kinds that look behind the very first version, by however little.
    pub low: Vec<String>,
    pub checks: Vec<(String, Check)>,
    pub marks: Vec<Mark>,
}

pub fn too_long(marks: &[Mark], rules: &Rules) -> bool {
    let sum = |f: fn(&Mark) -> u64| marks.iter().map(f).sum::<u64>() as f64;
    sum(|m| m.new[2]) > sum(|m| m.old[2]) * rules.max_slower
}

pub const REST: &str = "the others together";

/// Questions to answer: of these kinds, `rounds` rounds from `from` on. `first`: the old side is the very first version.
pub struct Ask<'k> {
    pub kinds: &'k dyn Fn(&str) -> bool,
    pub from: u64,
    pub rounds: u64,
    pub first: bool,
}

/// The rule in small steps, so that a change that goes nowhere costs little: only the weak point's own questions until it
/// is clearly ahead or hopeless, then the others, only to look for harm, and last the very first version, for what slid in
/// many small steps. `before`: a promising change's answers to earlier questions, judged with these.
pub fn steps(rules: &Rules, aim: &str, before: Vec<Mark>, ask: &mut dyn FnMut(&Ask) -> Result<Vec<Mark>, String>) -> Result<Judged, String> {
    let (mut mine, mut others): (Vec<Mark>, Vec<Mark>) = before.into_iter().partition(|m| m.kind == aim);
    let (mut n, mut c) = (0, compare(&mine));
    for (i, k) in rules.aim_rounds.iter().enumerate() {
        add(&mut mine, ask(&Ask { kinds: &|x| x == aim, from: n, rounds: *k, first: false })?);
        n += k;
        c = compare(&mine);
        if ahead(&c, rules.win_p) || c.net <= 0.0 || rules.stop_p.get(i).is_some_and(|p| c.luck > *p) {
            break;
        }
    }
    let mut out = Judged { checks: vec![(aim.to_string(), c)], ..Default::default() };
    out.tier = if ahead(&c, rules.win_p) { Tier::Active } else if behind(&c, rules.win_p) { Tier::Worse } else if c.net > 0.0 && c.luck <= rules.lean_p { Tier::Promising } else { Tier::Uncertain };
    if out.tier == Tier::Active {
        n = 0;
        for k in &rules.other_rounds {
            add(&mut others, ask(&Ask { kinds: &|x| x != aim, from: n, rounds: *k, first: false })?);
            n += k;
            out.checks.truncate(1);
            out.checks.extend(by_kind(&others));
            out.checks.push((REST.into(), compare(&others)));
            out.hurt = out.checks[1..].iter().filter(|(x, c)| c.net < 0.0 && c.luck <= if x == REST { rules.rest_p } else { rules.win_p }).map(|x| x.0.clone()).collect();
            if out.hurt.len() > 1 {
                out.hurt.retain(|x| x != REST); // the kinds say more
            }
            if !out.hurt.is_empty() {
                out.tier = Tier::Held;
                break;
            }
        }
    }
    if out.tier == Tier::Active && !others.is_empty() {
        let mut since = ask(&Ask { kinds: &|x| x != aim, from: 0, rounds: n, first: true })?;
        out.low = by_kind(&since).into_iter().filter(|(_, c)| behind(c, rules.first_p)).map(|x| x.0).collect();
        if !out.low.is_empty() {
            let low = out.low.clone();
            since.retain(|m| low.contains(&m.kind));
            add(&mut since, ask(&Ask { kinds: &|x| low.iter().any(|l| l == x), from: n, rounds: rules.first_rounds, first: true })?);
            for (x, c) in by_kind(&since) {
                if c.change <= -rules.fell {
                    (out.tier, out.slid) = (Tier::Held, true);
                    out.hurt.push(x.clone());
                }
                out.checks.push((format!("{x}, against the first version"), c));
            }
        }
    }
    mine.extend(others);
    if out.tier != Tier::Worse && too_long(&mine, rules) {
        out.tier = Tier::Uncertain;
    }
    out.marks = mine;
    Ok(out)
}

/// Each kind's own check, in the order of their names.
pub fn by_kind(marks: &[Mark]) -> Vec<(String, Check)> {
    let kinds: BTreeSet<&str> = marks.iter().map(|m| m.kind.as_str()).collect();
    kinds.into_iter().map(|k| (k.to_string(), compare(marks.iter().filter(|m| m.kind == k)))).collect()
}

/// Whether a kind fell somewhere along the kept versions, oldest first, each with its answers to the same questions (as
/// `new`). Every place to split them is tried, all before it against all after. A hint: it decides nothing. Gives each
/// falling kind with the place where the fall began.
pub fn trend(versions: &[Vec<Mark>], max_p: f64) -> Vec<(String, usize, Check)> {
    let Some(all) = versions.first() else { return vec![] };
    let kinds: BTreeSet<&str> = all.iter().map(|m| m.kind.as_str()).collect();
    let mean = |l: &[Vec<Mark>], i: usize| l.iter().map(|v| v[i].new[0] as f64 / v[i].new[1].max(1) as f64).sum::<f64>() / l.len() as f64;
    kinds.into_iter().filter_map(|k| {
        let of: Vec<usize> = (0..all.len()).filter(|i| all[*i].kind == k).collect();
        let mut best: Option<(usize, Check)> = None;
        for at in 1..versions.len() {
            let c = compare_gains(of.iter().map(|i| (if all[*i].group.is_empty() { &all[*i].q } else { &all[*i].group }, mean(&versions[at..], *i) - mean(&versions[..at], *i))).map(|(g, d)| (g.as_str(), d)));
            if behind(&c, max_p) && best.is_none_or(|b| c.change < b.1.change) {
                best = Some((at, c));
            }
        }
        best.map(|(at, c)| (k.to_string(), at, c))
    }).collect()
}

/// The same rule at once, for a test with no weak point in view: all questions together, and each kind for harm.
pub fn judge(rules: &Rules, marks: Vec<Mark>) -> Judged {
    let mut checks = by_kind(&marks);
    let all = compare(&marks);
    let hurt: Vec<String> = checks.iter().filter(|(_, c)| behind(c, CLEAR)).map(|x| x.0.clone()).collect();
    let tier = if behind(&all, CLEAR) {
        Tier::Worse
    } else if !hurt.is_empty() && ahead(&all, CLEAR) {
        Tier::Held
    } else if !hurt.is_empty() || all.net < 0.0 && all.luck <= rules.rest_p || too_long(&marks, rules) {
        Tier::Uncertain
    } else if ahead(&all, CLEAR) {
        Tier::Active
    } else if checks.iter().map(|x| &x.1).chain([&all]).any(|c| c.net > 0.0 && c.luck <= rules.lean_p) {
        Tier::Promising
    } else {
        Tier::Uncertain
    };
    checks.push(("all together".into(), all));
    Judged { tier, checks, marks, hurt, ..Default::default() }
}

/// A comparison as the record and the page keep it. The counts `before` and `after` are answers, of `of` each.
pub fn summary<'m>(marks: impl IntoIterator<Item = &'m Mark> + Clone) -> Value {
    let sum = |f: fn(&Mark) -> u64| marks.clone().into_iter().map(f).sum::<u64>();
    let mut v = check_json(&compare(marks.clone()));
    for (k, n) in [("of", sum(|m| m.new[1])), ("before", sum(|m| m.old[0])), ("after", sum(|m| m.new[0])), ("tokensBefore", sum(|m| m.old[2])), ("tokensAfter", sum(|m| m.new[2]))] {
        v[k] = json!(n);
    }
    v
}
pub fn check_json(c: &Check) -> Value {
    json!({ "questions": c.questions, "groups": c.groups, "fixed": c.fixed, "broke": c.broke, "change": c.change, "low": c.low, "high": c.high, "luck": c.luck })
}

/// A comparison in words.
pub fn sentence(c: &Value) -> String {
    let n = |k: &str| c[k].as_u64().unwrap_or(0);
    if n("questions") == 0 {
        return String::new();
    }
    let f = |k: &str| c[k].as_f64().unwrap_or(0.0);
    let points = |k: &str| {
        let t = format!("{:+.0}", f(k) * 100.0);
        if t == "-0" || t == "+0" { "0".into() } else { t }
    };
    let head = if n("of") > 0 { format!("{} of {} answers right before, {} after. ", n("before"), n("of"), n("after")) } else { String::new() };
    if n("fixed") + n("broke") == 0 {
        return format!("{head}No question changed.");
    }
    let luck = if f("luck") < 0.01 { "less than 1".into() } else { format!("{:.0}", f("luck") * 100.0) };
    format!("{head}Fixed {}, broke {} of {} questions. Change {} points (95% range {} to {}). Luck alone gives one this big {luck} in 100 times.", n("fixed"), n("broke"), n("questions"), points("change"), points("low"), points("high"))
}

/// Python's random.Random, so that both programs draw the same questions (MT19937, Matsumoto and Nishimura).
struct Twister {
    s: [u32; 624],
    i: usize,
}
impl Twister {
    fn new(seed: u32) -> Self {
        let mut s = [0u32; 624];
        s[0] = 19_650_218;
        for i in 1..624 {
            s[i] = 1_812_433_253u32.wrapping_mul(s[i - 1] ^ (s[i - 1] >> 30)).wrapping_add(i as u32);
        }
        let mut i = 1;
        for k in 0..624 + 623 {
            let x = s[i - 1] ^ (s[i - 1] >> 30);
            s[i] = if k < 624 { (s[i] ^ x.wrapping_mul(1_664_525)).wrapping_add(seed) } else { (s[i] ^ x.wrapping_mul(1_566_083_941)).wrapping_sub(i as u32) };
            i += 1;
            if i == 624 {
                s[0] = s[623];
                i = 1;
            }
        }
        s[0] = 0x8000_0000;
        Twister { s, i: 624 }
    }
    fn next(&mut self) -> u32 {
        if self.i == 624 {
            for k in 0..624 {
                let y = (self.s[k] & 0x8000_0000) | (self.s[(k + 1) % 624] & 0x7fff_ffff);
                self.s[k] = self.s[(k + 397) % 624] ^ (y >> 1) ^ if y & 1 == 1 { 0x9908_b0df } else { 0 };
            }
            self.i = 0;
        }
        let mut y = self.s[self.i];
        self.i += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680;
        y ^= (y << 15) & 0xefc6_0000;
        y ^ (y >> 18)
    }
    /// From 0 up to 1.
    fn random(&mut self) -> f64 {
        let (a, b) = (self.next() >> 5, self.next() >> 6);
        (a as f64 * 67_108_864.0 + b as f64) / 9_007_199_254_740_992.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULES: &str = include_str!("../tests/lab/improve-rules.json");

    /// tests/lab/improve-answers.json: made-up tests with what answers.py says of them (its rows as [old right, new right] for
    /// each round of a question).
    #[test]
    fn it_gives_the_same_numbers_and_verdicts_as_answers_py() {
        let rules = rules_of(&serde_json::from_str(RULES).unwrap()).unwrap();
        let cases: Vec<Value> = serde_json::from_str(include_str!("../tests/lab/improve-answers.json")).unwrap();
        let (mut seen, mut slid, mut fell) = (BTreeSet::new(), 0, 0);
        for (i, t) in cases.iter().enumerate() {
            // Each round of a question: [old, new, the first version].
            let ask = |kinds: &dyn Fn(&str) -> bool, first: u64, rounds: u64, old: usize| -> Vec<Mark> {
                t["questions"].as_array().unwrap().iter().filter(|q| kinds(q["kind"].as_str().unwrap())).map(|q| {
                    let of = |v: usize| [(first..first + rounds).filter(|r| q["right"][*r as usize][v] == 1).count() as u64, rounds, 0];
                    Mark { q: q["id"].as_str().unwrap().into(), kind: q["kind"].as_str().unwrap().into(), group: q["group"].as_str().unwrap_or("").into(), old: of(old), new: of(1) }
                }).collect()
            };
            let mut used = 0;
            let s = steps(&rules, t["aim"].as_str().unwrap(), vec![], &mut |a| {
                let l = ask(a.kinds, a.from, a.rounds, if a.first { 2 } else { 0 });
                // Its answers of the rounds before are there already.
                used += if a.first && a.from == 0 { 0 } else { l.len() as u64 * a.rounds };
                Ok(l)
            }).unwrap();
            let name = |t: Tier| match t { Tier::Active => "better", Tier::Worse => "worse", Tier::Held => "held", t => t.name() };
            assert_eq!((name(s.tier), used), (t["steps"][0].as_str().unwrap(), t["steps"][1].as_u64().unwrap()), "steps {i}");
            slid += usize::from(s.slid);
            let same = |a: &Check, b: &Value| {
                assert_eq!((a.questions, a.groups, a.fixed, a.broke), (b[0].as_u64().unwrap() as usize, b[1].as_u64().unwrap() as usize, b[2].as_u64().unwrap() as usize, b[3].as_u64().unwrap() as usize), "{i}");
                for (x, k) in [(a.change, 4), (a.low, 5), (a.high, 6), (a.luck, 7)] {
                    assert!((x - b[k].as_f64().unwrap()).abs() < 1e-9, "{i}: {a:?} {b}");
                }
            };
            let own: Vec<_> = s.checks.iter().filter(|c| !c.0.ends_with("the first version")).collect();
            for (k, c) in &own {
                same(c, &t["checks"][k]);
            }
            assert_eq!(own.len(), t["checks"].as_object().unwrap().len());
            let j = judge(&rules, ask(&|_| true, 0, 4, 0));
            assert_eq!(name(j.tier), t["judge"], "judge {i}");
            same(&j.checks.last().unwrap().1, &t["all"]);
            seen.extend([name(s.tier), name(j.tier)]);
            // The first version, the old one and the new one as three kept versions.
            let row = |v: usize| ask(&|_| true, 0, 4, v).into_iter().map(|m| Mark { new: m.old, ..m }).collect::<Vec<_>>();
            let got = trend(&[row(2), row(0), row(1)], 0.05);
            let want = t["trend"].as_object().unwrap();
            assert_eq!(got.len(), want.len(), "trend {i}");
            for (k, at, c) in &got {
                assert_eq!(json!(at), want[k][0], "trend {i}");
                same(c, &want[k][1]);
                fell += 1;
            }
        }
        assert!(slid > 0 && fell > 0, "{slid} {fell}");
        assert_eq!(seen.len(), 5, "every outcome is there: {seen:?}");
    }

    #[test]
    fn a_longer_version_is_not_kept_and_earlier_answers_count() {
        let rules = rules_of(&serde_json::from_str(RULES).unwrap()).unwrap();
        let list = |p: &str, kind: &str, n: u64, gain: bool, tokens: u64| (0..n).map(|i| Mark { q: format!("{p}{kind}{i}"), kind: kind.into(), group: String::new(), old: [0, 2, 100], new: [if gain { 2 } else { 0 }, 2, tokens] }).collect::<Vec<_>>();
        let run = |before: Vec<Mark>, gains: u64, tokens: u64| steps(&rules, "sums", before, &mut |a| Ok(if (a.kinds)("sums") { [list("a", "sums", gains, true, tokens), list("b", "sums", 6, false, tokens)].concat() } else { list("c", "names", 6, false, tokens) })).unwrap().tier;
        assert_eq!((run(vec![], 9, 120), run(vec![], 9, 130)), (Tier::Active, Tier::Uncertain));
        // Three right by themselves only lean; with those of an earlier test they are enough.
        assert_eq!(run(vec![], 3, 100), Tier::Uncertain);
        assert_eq!(run(list("old", "sums", 6, true, 100), 3, 100), Tier::Active);
        assert!(rules_of(&json!({ "practice": { "min_net": 4 } })).unwrap_err().contains("version 4"));
    }
}
