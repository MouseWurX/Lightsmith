// The fix most likely to help a change that won its own weak point but hurt another kind of question (improve_run.rs holds
// it back until then). What can go wrong, how to tell and what helps is the Models project's fixes.json, read from
// <home>/improve/tests/, so new findings need no new build. The sums are those of their needs.py; the test below checks
// them against it. How well this predicts the best fix is unproven in our lab, as we have yet to test.

use crate::improve_rules::Needs;
use serde_json::Value;
use std::collections::BTreeMap;

/// What was seen on the broken questions: practice questions of the hurt kinds that the older version got right and the held
/// one gets wrong.
#[derive(Clone, Debug, Default)]
pub struct Seen {
    /// What the held change was made to: skill, fact or weights.
    pub changed: String,
    pub broken: usize,
    /// On how many of the broken replies each sign stands.
    pub signs: BTreeMap<String, usize>,
    /// The share of the broken questions each fix's trial brought back.
    pub trials: BTreeMap<String, f64>,
    /// The share the held version got right when only asked again.
    pub again: Option<f64>,
    /// The fixes that failed already.
    pub tried: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Said {
    /// None: nothing is left to try.
    pub fix: Option<String>,
    /// "shown" by a trial, read from the "signs", or a "guess".
    pub how: &'static str,
    pub problem: Option<String>,
    pub why: String,
}

fn names(v: &Value) -> Vec<&str> {
    v.as_array().into_iter().flatten().filter_map(|f| f.as_str().or(f["name"].as_str())).collect()
}

/// Whether fixes.json can be used.
pub fn table_ok(t: &Value) -> Result<(), String> {
    let fixes = names(&t["fixes"]);
    let ok = |p: &Value| p["name"].is_string() && (p["sign"].is_string() && p["at_least"].is_number() || p["changed"].is_string()) && !names(&p["fixes"]).is_empty() && names(&p["fixes"]).iter().all(|f| fixes.contains(f));
    if fixes.is_empty() || !t["problems"].as_array().is_some_and(|l| !l.is_empty() && l.iter().all(ok)) {
        return Err("fixes.json isn't as docs/improve-sets.md describes it.".into());
    }
    Ok(())
}

pub fn predict(table: &Value, rules: &Needs, seen: &Seen) -> Said {
    let order = names(&table["fixes"]);
    let enough = seen.broken >= rules.min_broken;
    let share = |f: &str| seen.trials.get(f).copied().filter(|_| !seen.tried.iter().any(|t| t == f));
    let on = |p: &Value| seen.signs.get(p["sign"].as_str().unwrap_or("")).copied().unwrap_or(0);
    let here: Vec<&Value> = table["problems"].as_array().into_iter().flatten().filter(|p| if p["sign"].is_string() { enough && on(p) as f64 >= p["at_least"].as_f64().unwrap_or(1.0) * seen.broken as f64 } else { p["changed"] == seen.changed.as_str() }).collect();
    let name = |p: &Value| p["name"].as_str().unwrap_or("").to_string();
    if let Some(again) = seen.again.filter(|_| enough) {
        let bar = rules.brings_back.max(again + rules.over_luck);
        // The best one, and of two as good the cheaper one, which stands first.
        let best = order.iter().filter_map(|f| share(f).filter(|s| *s >= bar).map(|s| (*f, s))).fold(None, |b: Option<(&str, f64)>, x| if b.is_none_or(|b| x.1 > b.1) { Some(x) } else { b });
        if let Some((f, s)) = best {
            return Said { fix: Some(f.into()), how: "shown", problem: here.iter().find(|p| names(&p["fixes"]).contains(&f)).map(|p| name(p)), why: format!("it brought back {:.0}% of {} broken answers, against {:.0}% by asking again", 100.0 * s, seen.broken, 100.0 * again) };
        }
    }
    // One that looks like another problem is known only by its trial.
    let known: Vec<&&Value> = here.iter().filter(|p| p["needs_trial"].is_null()).collect();
    for p in &known {
        // One that failed, or whose trial brought back too little, isn't named.
        if let Some(f) = names(&p["fixes"]).into_iter().find(|f| !(seen.tried.iter().any(|t| t == f) || enough && share(f).is_some())) {
            let signs = p["sign"].is_string();
            let why = if signs { format!("{}: {} of {} broken answers", name(p), on(p), seen.broken) } else if enough { name(p) } else { format!("{}, and {} broken answers are too few to tell more", name(p), seen.broken) };
            return Said { fix: Some(f.into()), how: if signs { "signs" } else { "guess" }, problem: Some(name(p)), why };
        }
    }
    Said { fix: None, how: "guess", problem: known.first().map(|p| name(p)), why: "every fix known for it has been tried".into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// tests/lab/improve-needs.json: made-up cases with what needs.py says of them.
    #[test]
    fn it_names_the_same_fix_as_needs_py() {
        let read = |t: &str| serde_json::from_str::<Value>(t).unwrap();
        let table = read(include_str!("../tests/lab/improve-fixes.json"));
        table_ok(&table).unwrap();
        assert!(table_ok(&Value::Null).is_err() && table_ok(&serde_json::json!({ "fixes": [{ "name": "a" }], "problems": [{ "name": "x", "changed": "skill", "fixes": ["b"] }] })).is_err());
        let rules = crate::improve_rules::rules_of(&read(include_str!("../tests/lab/improve-rules.json"))).unwrap().needs;
        for (i, c) in read(include_str!("../tests/lab/improve-needs.json")).as_array().unwrap().iter().enumerate() {
            let seen = Seen {
                changed: c["changed"].as_str().unwrap().into(),
                broken: c["broken"].as_u64().unwrap() as usize,
                signs: c["signs"].as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.as_u64().unwrap() as usize)).collect(),
                trials: c["trials"].as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.as_f64().unwrap())).collect(),
                again: c["again"].as_f64(),
                tried: names(&c["tried"]).iter().map(|s| s.to_string()).collect(),
            };
            let got = predict(&table, &rules, &seen);
            assert_eq!((got.fix.as_deref(), got.how, got.problem.as_deref(), got.why.as_str()), (c["fix"].as_str(), c["how"].as_str().unwrap(), c["problem"].as_str(), c["why"].as_str().unwrap()), "case {i}: {c}");
        }
    }
}
