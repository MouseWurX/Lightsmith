//! Review, fix, test until the work is done (Bob's done-loop.js, Bob #501 and #502; the owner, Dec 14 2026: "a review
//! fix test loop that only finishes when it's complete"). No round count at all. The only ends are:
//!
//! - done: the review says "Looks right.";
//! - settled: the model's own judgement that another round wouldn't really improve it ([`judge_task`]);
//! - stuck: a round came back exactly the same as an earlier one, and a different approach didn't get past it
//!   ([`stuck_step`], the last safety net);
//! - stopped: Stop was pressed.
//!
//! The loop itself runs in flow.rs (`Turn::done_loop`), for Max's plan check and for the review of a High or Max answer
//! with Effort on one brain.

use serde_json::Value;

/// Spaces and line breaks collapsed, nothing else loosened (done-loop.js flat).
fn flat(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// One round's print: what the review said, the work (the answer as it stands and every tool call of the fix) and the
/// tests (every tool result of the fix). Each part is compared as exact text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Print {
    findings: String,
    work: String,
    tests: String,
}

/// done-loop.js roundPrint.
pub fn round_print(findings: &str, work: &[String], tests: &[String]) -> Print {
    Print { findings: flat(findings), work: flat(&work.join("\n")), tests: flat(&tests.join("\n")) }
}

/// What the loop does after a round that still found something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Fix again.
    Go,
    /// Fix again, a different way: the last round changed nothing.
    Tactic,
    /// Stop: the round after the change of tactic repeated too.
    Stuck,
}

/// done-loop.js stuckStep. `prints`: the rounds so far, oldest first. `tactic_at`: the round (an index into `prints`)
/// where a change of tactic was asked for, if one was.
pub fn stuck_step(prints: &[Print], tactic_at: Option<usize>) -> Step {
    let n = prints.len();
    if n < 2 {
        return Step::Go;
    }
    let now = &prints[n - 1];
    if !prints[..n - 1].iter().any(|p| p == now) {
        return Step::Go;
    }
    match tactic_at {
        None => Step::Tactic,
        // Stuck only when the round after the change of tactic repeats too.
        Some(t) if n - 1 > t => Step::Stuck,
        Some(_) => Step::Go,
    }
}

/// done-loop.js TACTIC_NOTE: goes before the fix note when the last round changed nothing.
pub const TACTIC_NOTE: &str = "Your last round changed nothing: the review found the same things, the work came out the same and the checks gave the same results. Don't repeat it. Try a different approach this time (another way to fix it, another tool, another order, or check your assumptions from the start).";

/// The review's open points without its verdict, at most `n` characters.
fn open_points(open: &str, n: usize) -> String {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"(?i)^[^A-Za-z0-9_]*(?:improve it:|needs fixes:?)\s*").expect("verdict"));
    crate::js::slice(&re.replace(&flat(open), ""), n)
}

/// done-loop.js stuckLine: the plain line when the loop stops stuck (no warning sign: Lightsmith uses none).
pub fn stuck_line(open: &str) -> String {
    let left = open_points(open, 1500);
    format!(
        "**Stopped: stuck.** A round came back exactly the same as an earlier one (the same review, the same work and the same check results), and trying a different approach didn't get past it. It isn't finished. Still open:\n{}",
        if left.is_empty() { "(the review gave no points)" } else { &left }
    )
}

/// done-loop.js roundWork: the tool calls and results in `msgs` from `from`, the work and tests parts of a round's print.
pub fn round_work(msgs: &[Value], from: usize, answer: &str) -> (Vec<String>, Vec<String>) {
    let added = &msgs[from.min(msgs.len())..];
    let mut work = vec![answer.to_string()];
    for m in added {
        for c in m.get("tool_calls").and_then(Value::as_array).into_iter().flatten() {
            let name = c.pointer("/function/name").or_else(|| c.get("name")).and_then(Value::as_str).unwrap_or("");
            let args = match c.pointer("/function/arguments").or_else(|| c.get("arguments")) {
                Some(Value::String(s)) => s.clone(),
                Some(v) => v.to_string(),
                None => "{}".into(),
            };
            work.push(format!("{name}({args})"));
        }
    }
    let tests = added.iter().filter(|m| m["role"] == "tool").map(|m| m.get("content").and_then(Value::as_str).unwrap_or("").to_string()).collect();
    (work, tests)
}

/// done-loop.js judgeTask: after a second review that still finds something, the model judges whether another round
/// would really improve the work.
pub fn judge_task(history: &[String], latest: &str) -> String {
    let n = history.len();
    let list: Vec<String> = history.iter().enumerate().map(|(i, h)| format!("{}. {}", i + 1, crate::js::slice(&flat(h), 600))).collect();
    format!(
        "You have reviewed and reworked this {n} time{}. What each review found, oldest first:\n{}\n\nThe latest review found:\n{}\n\nDecide for yourself: would one more round of fixing make a real improvement the user would notice (something wrong made right, something missing added, a failing check passing), or are these points minor, matters of taste, things you can't fix, or the same points coming back? Don't fix anything now. Answer with exactly one first line, \"Another round: yes\" or \"Another round: no\", then one plain line saying why.",
        if n == 1 { "" } else { "s" },
        list.join("\n"),
        crate::js::slice(&flat(latest), 1500)
    )
}

/// Markdown and quotes read through, so a "no" is never missed.
fn plain_words(t: &str) -> String {
    t.chars().filter(|c| !matches!(c, '*' | '_' | '`' | '"' | '\'' | '#' | '>')).collect()
}

/// done-loop.js judgeSaysGo: another round unless the answer says "Another round: no" (a "yes" on the first line wins).
pub fn judge_says_go(text: &str) -> bool {
    static NO: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static YES: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let no = NO.get_or_init(|| regex::Regex::new(r"(?i)another round:\s*no\b").expect("no"));
    let yes = YES.get_or_init(|| regex::Regex::new(r"(?i)another round:\s*yes\b").expect("yes"));
    let plain = plain_words(text);
    !no.is_match(&plain) || yes.is_match(plain.split('\n').next().unwrap_or(""))
}

/// done-loop.js settledLine: the plain line when the model judged another round wouldn't help.
pub fn settled_line(why: &str, open: &str) -> String {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"(?i)^.*another round:\s*no\.?").expect("settled"));
    let reason = crate::js::slice(&flat(&re.replace(&plain_words(why), "")), 400);
    let left = open_points(open, 1200);
    format!(
        "**Stopped here: I judged another round wouldn't improve it.**{}{}",
        if reason.is_empty() { String::new() } else { format!(" {reason}") },
        if left.is_empty() { String::new() } else { format!("\nStill open (minor, or not mine to fix):\n{left}") }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn p(f: &str) -> Print {
        round_print(f, &["answer".into()], &[])
    }

    #[test]
    fn a_new_round_goes_on_and_a_repeat_asks_for_another_way_first() {
        assert_eq!(stuck_step(&[p("a")], None), Step::Go);
        assert_eq!(stuck_step(&[p("a"), p("b")], None), Step::Go);
        assert_eq!(stuck_step(&[p("a"), p("a")], None), Step::Tactic);
        // The round right after the change of tactic repeats too: stuck.
        assert_eq!(stuck_step(&[p("a"), p("a"), p("a")], Some(1)), Step::Stuck);
        // Spaces don't count, words do.
        assert_eq!(stuck_step(&[p("a  b"), p("a\nb")], None), Step::Tactic);
        assert_eq!(stuck_step(&[p("a b"), p("a c")], None), Step::Go);
    }

    #[test]
    fn the_judge_settles_only_on_a_plain_no() {
        assert!(judge_says_go("Another round: yes\nThe test still fails."));
        assert!(!judge_says_go("**Another round:** no\nOnly taste is left."));
        assert!(!judge_says_go("Another round: no. Minor points."));
        assert!(judge_says_go("I think so."));
        assert_eq!(settled_line("Another round: no. Only taste is left.", "Improve it: a comma"), "**Stopped here: I judged another round wouldn't improve it.** Only taste is left.\nStill open (minor, or not mine to fix):\na comma");
    }

    #[test]
    fn the_stuck_line_names_what_is_open_without_a_warning_sign() {
        let line = stuck_line("Improve it: the test still fails");
        assert!(line.starts_with("**Stopped: stuck.**"));
        assert!(line.ends_with("Still open:\nthe test still fails"));
        assert!(stuck_line("").ends_with("(the review gave no points)"));
    }

    #[test]
    fn a_rounds_work_is_its_calls_and_its_tests_are_their_results() {
        let msgs = vec![
            json!({ "role": "user", "content": "x" }),
            json!({ "role": "assistant", "content": "", "tool_calls": [{ "function": { "name": "edit_file", "arguments": { "path": "a" } } }] }),
            json!({ "role": "tool", "content": "Saved a" }),
        ];
        let (work, tests) = round_work(&msgs, 1, "the answer");
        assert_eq!(work, vec!["the answer".to_string(), "edit_file({\"path\":\"a\"})".to_string()]);
        assert_eq!(tests, vec!["Saved a".to_string()]);
    }

    #[test]
    fn the_judge_reads_every_review_so_far() {
        let t = judge_task(&["one".into(), "two".into()], "three");
        assert!(t.starts_with("You have reviewed and reworked this 2 times. What each review found, oldest first:\n1. one\n2. two\n\nThe latest review found:\nthree"));
    }
}
