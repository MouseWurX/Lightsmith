//! make_password (Bob's passwords.js): a password, passphrase or PIN made with the operating system's secure random
//! numbers, never by the model, which would make guessable ones. The result goes straight to the person in a box with
//! Copy (a `secret-note` event): it isn't kept in the chat, the log or the tool record, and the model is only told
//! that one was made and how strong it is.

use crate::js;
use serde_json::{json, Value};

pub const OFF: &str = "The password generator is off. It can be turned on in Settings, Tools, Password generator.";
const NOTE: &str = "Made with this computer's secure random numbers. Not saved anywhere and not read aloud: copy it now.";

const LOWER: &str = "abcdefghijkmnopqrstuvwxyz";
const UPPER: &str = "ABCDEFGHJKLMNPQRSTUVWXYZ";
const DIGITS: &str = "23456789";
const SYMBOLS: &str = "!#$%&*+-=?@^_~";
/// Plain, everyday words of 4 and 5 letters (Bob's word-game lists, so no rude or odd words).
const WORDS: &str = include_str!("../../data/passphrase-words.txt");

fn words() -> Vec<&'static str> {
    WORDS.lines().map(str::trim).filter(|w| !w.is_empty()).collect()
}

/// A whole number 0..n-1. The app's comes from the operating system; tests pass their own.
pub type Pick<'a> = &'a mut dyn FnMut(usize) -> Result<usize, String>;

/// Even picks from the operating system's secure random numbers: a draw past the last whole multiple of `n` is thrown
/// back, so no result is likelier than another. No secure numbers means no password, never a weaker one.
pub fn secure(n: usize) -> Result<usize, String> {
    let n = n as u64;
    let top = u64::MAX - u64::MAX % n;
    loop {
        let mut b = [0u8; 8];
        getrandom::getrandom(&mut b).map_err(|e| format!("this computer gave no secure random numbers ({e}), so no password was made."))?;
        let v = u64::from_le_bytes(b);
        if v < top {
            return Ok((v % n) as usize);
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct Made {
    pub text: String,
    pub bits: i64,
    pub kind: &'static str,
}

fn bits(pool: usize, n: usize) -> i64 {
    js::round((pool as f64).log2() * n as f64) as i64
}

fn strength(b: i64) -> &'static str {
    match b {
        100.. => "very strong",
        75.. => "strong",
        55.. => "fair",
        _ => "weak",
    }
}

/// Math.max(lo, Math.min(hi, Math.round(Number(v) || default))).
fn count(v: Option<&Value>, default: f64, lo: f64, hi: f64) -> usize {
    let n = v.filter(|v| !v.is_null()).map_or(f64::NAN, |v| js::number(Some(v)));
    let n = if n.is_nan() || n == 0.0 { default } else { n };
    js::round(n).clamp(lo, hi) as usize
}

pub fn make(args: &Value, rnd: Pick) -> Result<Made, String> {
    let kind = args.get("kind").and_then(Value::as_str).unwrap_or("password");
    let on = |k: &str| js::truthy(args.get(k));
    if kind == "passphrase" {
        let all = words();
        let n = count(args.get("words"), 5.0, 3.0, 12.0);
        let sep = args.get("separator").and_then(Value::as_str).filter(|s| ["-", " ", ".", "_", ""].contains(s)).unwrap_or("-");
        let mut list = Vec::new();
        for _ in 0..n {
            list.push(all[rnd(all.len())?].to_string());
        }
        // One word gets a capital and a digit, which many sites ask for.
        let at = rnd(n)?;
        let digit = rnd(10)?;
        list[at] = format!("{}{}{digit}", list[at][..1].to_uppercase(), &list[at][1..]);
        return Ok(Made { text: list.join(sep), bits: bits(all.len(), n) + js::round((n as f64 * 10.0).log2()) as i64, kind: "passphrase" });
    }
    if kind == "pin" || on("digitsOnly") {
        let n = count(args.get("length"), 6.0, 4.0, 20.0);
        let mut text = String::new();
        for _ in 0..n {
            text.push_str(&rnd(10)?.to_string());
        }
        return Ok(Made { text, bits: bits(10, n), kind: "pin" });
    }
    let n = count(args.get("length"), 20.0, 8.0, 128.0);
    let mut sets = if on("lookalikes") { vec!["abcdefghijklmnopqrstuvwxyz", "ABCDEFGHIJKLMNOPQRSTUVWXYZ", "0123456789"] } else { vec![LOWER, UPPER, DIGITS] };
    if args.get("symbols").is_none_or(|v| js::truthy(Some(v))) {
        sets.push(SYMBOLS);
    }
    let all: Vec<u8> = sets.concat().into_bytes();
    // One from each kind first (sites ask for it), the rest from all, then shuffled (Fisher-Yates).
    let mut chars: Vec<u8> = Vec::new();
    for s in &sets {
        chars.push(s.as_bytes()[rnd(s.len())?]);
    }
    while chars.len() < n {
        chars.push(all[rnd(all.len())?]);
    }
    for i in (1..chars.len()).rev() {
        let j = rnd(i + 1)?;
        chars.swap(i, j);
    }
    Ok(Made { text: String::from_utf8(chars).expect("plain characters"), bits: bits(all.len(), n), kind: "password" })
}

/// The tool. The secrets leave only through `emit`; where nobody is there to see the box (a routine), none is made.
pub fn run(args: &Value, on: bool, emit: Option<&dyn Fn(Value)>, rnd: Pick) -> Result<String, String> {
    if !on {
        return Ok(OFF.into());
    }
    let Some(emit) = emit else { return Err("a password is only shown in the chat window, so none was made here.".into()) };
    let n = count(args.get("count"), 1.0, 1.0, 5.0);
    let mut made = Vec::new();
    for _ in 0..n {
        made.push(make(args, rnd)?);
    }
    let (kind, many) = (made[0].kind, n > 1);
    let name = if kind == "pin" { "PIN" } else { kind };
    let s = if many { "s" } else { "" };
    emit(json!({ "type": "secret-note", "title": format!("Your new {name}{s}"), "items": made.iter().map(|m| m.text.clone()).collect::<Vec<_>>(), "note": NOTE }));
    let (are, them) = if many { ("They are", "them") } else { ("It is", "it") };
    Ok(format!(
        "Made {n} {kind}{s} ({}, about {} bits). {are} shown to the user in a box with a Copy button. You don't know {them}: never write a password in your reply. Say in one line it's in the box, and suggest keeping it in a password manager.",
        strength(made[0].bits),
        made[0].bits
    ))
}

pub fn summary(args: &Value) -> String {
    format!("make {}", if js::truthy(args.get("kind")) { js::string(args.get("kind")) } else { "password".into() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn each_kind_is_made_as_asked() {
        let mut r = secure;
        let p = make(&json!({}), &mut r).unwrap();
        assert_eq!((p.text.len(), p.kind), (20, "password"));
        assert_eq!(strength(p.bits), "very strong");
        for set in [LOWER, UPPER, DIGITS, SYMBOLS] {
            assert!(p.text.chars().any(|c| set.contains(c)), "one of each kind: {}", p.text);
        }
        assert!(make(&json!({ "symbols": false, "length": 40 }), &mut r).unwrap().text.chars().all(|c| c.is_ascii_alphanumeric()));
        assert_eq!(make(&json!({ "length": 3 }), &mut r).unwrap().text.len(), 8);
        let pin = make(&json!({ "kind": "pin" }), &mut r).unwrap();
        assert!(pin.text.len() == 6 && pin.text.chars().all(|c| c.is_ascii_digit()) && strength(pin.bits) == "weak");
        let mut zero = |_: usize| Ok(0);
        assert_eq!(make(&json!({ "kind": "passphrase", "words": 3 }), &mut zero).unwrap().text, "Able0-able-able");
        assert!(words().len() > 1800);
    }

    #[test]
    fn the_model_never_sees_it() {
        let seen = RefCell::new(Vec::new());
        let emit = |e: Value| seen.borrow_mut().push(e);
        let text = run(&json!({ "count": 2 }), true, Some(&emit), &mut secure).unwrap();
        let ev = seen.borrow()[0].clone();
        assert_eq!((ev["type"].as_str(), ev["title"].as_str()), (Some("secret-note"), Some("Your new passwords")));
        for i in ev["items"].as_array().unwrap() {
            assert!(!text.contains(i.as_str().unwrap()));
        }
        assert!(text.starts_with("Made 2 passwords (very strong, about "), "{text}");
        assert_eq!(run(&json!({}), false, Some(&emit), &mut secure).unwrap(), OFF);
        assert!(run(&json!({}), true, None, &mut secure).is_err());
        // No secure numbers: no password.
        assert!(run(&json!({}), true, Some(&emit), &mut |_| Err("none".into())).is_err());
        assert_eq!(seen.borrow().len(), 1);
    }
}
