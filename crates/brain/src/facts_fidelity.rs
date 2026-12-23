//! The golden fidelity check: before a brain reads a whole pack, it reads a small set of passages whose facts are
//! known (golden_facts.jsonl, written for Lightsmith) and must get at least `GATE` of them right, so a brain that
//! misreads or invents facts is caught in a minute instead of after a day of reading. Ported from the knowledge
//! pipeline correction written for Bob (handoff 47, 11 Dec 2026).

use crate::library_facts::{parse, prompt_for, Entry};
use serde_json::Value;
use std::collections::HashSet;

/// Share of the known facts a brain must read right before it reads a whole pack.
pub const GATE: f64 = 0.9;

const GOLDEN: &str = include_str!("golden_facts.jsonl");

/// One passage of the set and the facts it states.
pub struct Golden {
    pub title: String,
    pub text: String,
    pub facts: Vec<Entry>,
}

pub fn golden() -> Vec<Golden> {
    GOLDEN
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .map(|v| Golden {
            title: v["title"].as_str().unwrap_or("").to_string(),
            text: v["text"].as_str().unwrap_or("").to_string(),
            facts: v["facts"].as_array().into_iter().flatten().map(Entry::from_json).collect(),
        })
        .collect()
}

/// How a brain did on the set.
#[derive(Debug, Clone, PartialEq)]
pub struct Score {
    /// Known facts it read right.
    pub found: usize,
    /// Known facts in the set.
    pub expected: usize,
    /// Facts it gave about a known thing and property with a value the passage doesn't state.
    pub wrong: usize,
    /// Passages it gave no answer for.
    pub failed: usize,
}

impl Score {
    /// found / (expected + wrong): missing a fact and inventing one both cost.
    pub fn fidelity(&self) -> f64 {
        if self.expected + self.wrong == 0 {
            return 0.0;
        }
        self.found as f64 / (self.expected + self.wrong) as f64
    }
    pub fn passes(&self) -> bool {
        self.fidelity() >= GATE
    }
}

fn words(s: &str) -> HashSet<String> {
    crate::knowledge::words(s).into_iter().collect()
}

/// Names match when one's words hold all the other's ("water" and "pure water at 4 C").
fn same_name(a: &str, b: &str) -> bool {
    let (a, b) = (words(a), words(b));
    !a.is_empty() && !b.is_empty() && (a.is_subset(&b) || b.is_subset(&a))
}

/// Properties match when they share a word ("density" and "maximum density").
fn same_property(a: &str, b: &str) -> bool {
    !words(a).is_disjoint(&words(b))
}

fn number(s: &str) -> Option<f64> {
    s.replace('\u{2212}', "-").replace([',', ' '], "").parse::<f64>().ok()
}

/// Values match as numbers when both are numbers, else as words one holds the other of.
fn same_value(a: &str, b: &str) -> bool {
    match (number(a), number(b)) {
        // Formulas compare by their symbols, in any spelling.
        _ if crate::fact_keys::formula_like(a) || crate::fact_keys::formula_like(b) => {
            let (a, b) = (crate::fact_keys::squash(a), crate::fact_keys::squash(b));
            // With or without its left side.
            a == b || a.ends_with(&format!("={b}")) || b.ends_with(&format!("={a}"))
        }
        (Some(x), Some(y)) => (x - y).abs() <= 1e-6 * x.abs().max(y.abs()).max(1e-12),
        _ => {
            let (a, b) = (crate::lightwell::key_of(a), crate::lightwell::key_of(b));
            !a.is_empty() && !b.is_empty() && (a.contains(&b) || b.contains(&a))
        }
    }
}

/// Scores the facts a brain read from each golden passage (`got[i]` for passage i).
pub fn score(set: &[Golden], got: &[Option<Vec<Entry>>]) -> Score {
    let mut s = Score { found: 0, expected: 0, wrong: 0, failed: 0 };
    for (g, got) in set.iter().zip(got) {
        s.expected += g.facts.len();
        let Some(got) = got else {
            s.failed += 1;
            continue;
        };
        for want in &g.facts {
            if got.iter().any(|e| same_name(&e.thing, &want.thing) && same_property(&e.property, &want.property) && same_value(&e.value, &want.value)) {
                s.found += 1;
            }
        }
        for e in got {
            let about: Vec<&Entry> = g.facts.iter().filter(|w| same_name(&e.thing, &w.thing) && same_property(&e.property, &w.property)).collect();
            if !about.is_empty() && !about.iter().any(|w| same_value(&e.value, &w.value)) {
                s.wrong += 1;
            }
        }
    }
    s
}

/// Has the brain behind `ask` read the golden set with the reading rules `rules`, and scores it.
pub fn check(rules: &str, ask: &dyn Fn(&str) -> Result<String, String>) -> Score {
    let set = golden();
    let got: Vec<Option<Vec<Entry>>> = set.iter().map(|g| ask(&prompt_for(rules, &g.title, &g.text)).ok().map(|r| parse(&r, "golden", "golden", &g.title))).collect();
    score(&set, &got)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(e: &Entry) -> String {
        serde_json::json!({ "thing": e.thing, "property": e.property, "value": e.value, "unit": e.unit, "scope": e.scope }).to_string()
    }

    #[test]
    fn the_golden_set_is_clean_and_whole() {
        let set = golden();
        assert!(set.len() >= 10);
        assert!(set.iter().map(|g| g.facts.len()).sum::<usize>() >= 20);
        for g in &set {
            assert_eq!(crate::passage_quality::passage_quality(&g.text, false), 1.0, "{} must be clean text", g.title);
            for f in &g.facts {
                // Every known fact is stated in its passage, number for number.
                assert!(g.text.replace(',', "").contains(f.value.split(' ').next().unwrap_or("")), "{}: {} not in the passage", g.title, f.value);
            }
        }
    }

    #[test]
    fn a_brain_that_reads_right_passes_the_gate() {
        let set = golden();
        let ask = |p: &str| -> Result<String, String> { Ok(set.iter().find(|g| p.ends_with(&g.text)).map(|g| g.facts.iter().map(line).collect::<Vec<_>>().join("\n")).unwrap_or_default()) };
        let s = check("", &ask);
        assert_eq!(s.found, s.expected);
        assert_eq!(s.wrong, 0);
        assert!(s.passes());
    }

    #[test]
    fn a_brain_that_misreads_or_says_nothing_fails_the_gate() {
        let set = golden();
        // Every number off by one: all wrong.
        let bad = |p: &str| -> Result<String, String> {
            Ok(set
                .iter()
                .find(|g| p.ends_with(&g.text))
                .map(|g| g.facts.iter().map(|f| Entry { value: number(&f.value).map(|n| (n + 1.0).to_string()).unwrap_or("something else".into()), ..f.clone() }).map(|e| line(&e)).collect::<Vec<_>>().join("\n"))
                .unwrap_or_default())
        };
        let s = check("", &bad);
        assert!(s.fidelity() < 0.2, "{s:?}");
        assert!(!s.passes());
        let silent = |_: &str| -> Result<String, String> { Err("no answer".into()) };
        let s = check("", &silent);
        assert_eq!(s.failed, golden().len());
        assert!(!s.passes());
    }

    #[test]
    fn loose_names_and_scoped_values_still_match() {
        assert!(same_name("water", "pure water at 4 C"));
        assert!(same_property("density", "maximum density"));
        assert!(same_value("384,400", "384400"));
        assert!(same_value("Cargo", "cargo"));
        assert!(!same_value("343", "1480"));
    }
}
