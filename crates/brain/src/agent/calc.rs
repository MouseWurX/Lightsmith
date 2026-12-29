// calc.js: the calculate tool ("Let Bob use a calculator", More tools; on unless switched off). Sums are worked out by
// code, not in the brain's head: + - × ÷, powers, percent, brackets, roots, rounding, trigonometry and logs, and unit
// conversions. Whole numbers and decimals are exact (fractions of big whole numbers, bigint.rs), so 0.1 + 0.2 is 0.3;
// roots, logs and trigonometry are decimals to 15 places, and the answer says "about" when it was rounded. Nothing is
// run as code: the sum is read by a small parser, as in Node.
//
// Node's ways kept: the word "constructor" is a function (every JavaScript object has one): constructor(x) gives x
// back; a decimal inside it fails at once with the words Node's next step fails with ("Cannot mix BigInt and other
// types, use explicit conversions"). A unit named "constructor" or "__proto__" counts as a temperature, as Node's
// plain-object lookup finds it. Math's sin, log and the rest come from this computer's maths library, which may differ
// from V8's in the last bit; answers are rounded to 15 digits, so this is unproven in our lab, as we have yet to test,
// for the last digit of some of them.

use super::bigint::Big;
use crate::js;
use serde_json::Value;
use std::cmp::Ordering;

const MAX_DIGITS: usize = 400;
const OFF: &str = "The calculator is off. It can be turned on in Settings, Tools, Calculator.";
const FUNC_NAMES: &[&str] = &["sqrt", "cbrt", "abs", "round", "floor", "ceil", "sin", "cos", "tan", "asin", "acos", "atan", "sind", "cosd", "tand", "ln", "log", "log10", "log2", "exp", "min", "max", "avg", "sum"];

type R<T> = Result<T, String>;

/// A number: exact (a fraction in lowest terms, the bottom above zero) or a decimal.
#[derive(Clone, Debug)]
pub enum V {
    E(Big, Big),
    F(f64),
}
use V::{E, F};

fn one() -> Big {
    Big::from_i64(1)
}

/// gcd: never 0 (gcd(0, 0) is 1, as Node's `a || 1n`).
fn gcd(a: &Big, b: &Big) -> Big {
    let (mut a, mut b) = (a.abs(), b.abs());
    while !b.is_zero() {
        let r = a.rem(&b);
        a = b;
        b = r;
    }
    if a.is_zero() {
        one()
    } else {
        a
    }
}

fn frac(n: Big, d: Big) -> R<V> {
    if d.is_zero() {
        return Err("That divides by zero.".into());
    }
    let (n, d) = if d.is_neg() { (n.neg(), d.neg()) } else { (n, d) };
    let g = gcd(&n, &d);
    Ok(E(n.div(&g), d.div(&g)))
}

fn whole(n: Big) -> V {
    E(n, one())
}

fn to_float(v: &V) -> f64 {
    match v {
        E(n, d) => n.to_f64() / d.to_f64(),
        F(f) => *f,
    }
}

fn settle(v: V) -> V {
    match &v {
        E(n, d) if n.to_string().len() > MAX_DIGITS || d.to_string().len() > MAX_DIGITS => F(to_float(&v)),
        _ => v,
    }
}

fn pow10(k: usize) -> Big {
    Big::from_i64(10).pow(k as u64)
}

fn parse_number(s: &str) -> R<V> {
    let lower = s.to_ascii_lowercase();
    let (mant, exp) = match lower.split_once('e') {
        Some((m, e)) => (m, Some(e)),
        None => (lower.as_str(), None),
    };
    let (whole_part, dec) = match mant.split_once('.') {
        Some((w, d)) => (w, d),
        None => (mant, ""),
    };
    let digits = |t: &str| t.bytes().all(|b| b.is_ascii_digit());
    let exp_ok = exp.is_none_or(|e| {
        let e = e.strip_prefix(['+', '-']).unwrap_or(e);
        !e.is_empty() && digits(e)
    });
    if !digits(whole_part) || !digits(dec) || !exp_ok || (whole_part.is_empty() && dec.is_empty()) {
        return Err(format!("\"{s}\" isn't a number."));
    }
    let e: f64 = exp.map(|e| e.parse::<f64>().unwrap_or(0.0)).unwrap_or(0.0);
    if e.abs() > 300.0 {
        return Ok(F(s.parse::<f64>().unwrap_or(f64::NAN)));
    }
    let w = if whole_part.is_empty() { "0" } else { whole_part };
    let mut n = Big::parse(&format!("{w}{dec}"));
    let mut d = pow10(dec.len());
    let e = e as i64;
    if e > 0 {
        n = n.mul(&pow10(e as usize));
    } else if e < 0 {
        d = d.mul(&pow10((-e) as usize));
    }
    frac(n, d)
}

fn add(a: &V, b: &V) -> R<V> {
    match (a, b) {
        (E(an, ad), E(bn, bd)) => frac(an.mul(bd).add(&bn.mul(ad)), ad.mul(bd)),
        _ => Ok(F(to_float(a) + to_float(b))),
    }
}
fn neg(a: &V) -> V {
    match a {
        E(n, d) => E(n.neg(), d.clone()),
        F(f) => F(-f),
    }
}
fn sub(a: &V, b: &V) -> R<V> {
    add(a, &neg(b))
}
fn mul(a: &V, b: &V) -> R<V> {
    match (a, b) {
        (E(an, ad), E(bn, bd)) => frac(an.mul(bn), ad.mul(bd)),
        _ => Ok(F(to_float(a) * to_float(b))),
    }
}
fn div(a: &V, b: &V) -> R<V> {
    let zero = match b {
        E(n, _) => n.is_zero(),
        F(f) => *f == 0.0,
    };
    if zero {
        return Err("That divides by zero.".into());
    }
    match (a, b) {
        (E(an, ad), E(bn, bd)) => frac(an.mul(bd), ad.mul(bn)),
        _ => Ok(F(to_float(a) / to_float(b))),
    }
}

/// JavaScript's `**`.
fn js_pow(a: f64, b: f64) -> f64 {
    if b.is_nan() || (a.abs() == 1.0 && b.is_infinite()) {
        return f64::NAN;
    }
    a.powf(b)
}

fn pow(a: &V, b: &V) -> R<V> {
    if let (E(an, ad), E(bn, bd)) = (a, b) {
        if *bd == one() && bn.compare(&Big::from_i64(-1000)) != Ordering::Less && bn.compare(&Big::from_i64(1000)) != Ordering::Greater {
            let e = bn.abs().to_i64().unwrap_or(0) as u64;
            if an.is_zero() && bn.is_neg() {
                return Err("That divides by zero.".into());
            }
            let r = frac(an.pow(e), ad.pow(e))?;
            return match r {
                E(rn, rd) if bn.is_neg() => frac(rd, rn),
                r => Ok(r),
            };
        }
    }
    let out = js_pow(to_float(a), to_float(b));
    if out.is_nan() {
        return Err("That power has no real answer (a negative number to a fraction).".into());
    }
    Ok(F(out))
}

fn modulo(a: &V, b: &V) -> R<V> {
    if let (E(an, ad), E(bn, bd)) = (a, b) {
        if bn.is_zero() {
            return Err("That divides by zero.".into());
        }
        let q = an.mul(bd).div(&ad.mul(bn));
        return sub(a, &mul(b, &whole(q))?);
    }
    Ok(F(to_float(a) % to_float(b)))
}

fn factorial(a: &V) -> R<V> {
    let E(n, d) = a else { return Err("Factorial (!) needs a whole number of 0 or more.".into()) };
    if *d != one() || n.is_neg() {
        return Err("Factorial (!) needs a whole number of 0 or more.".into());
    }
    if n.compare(&Big::from_i64(500)) == Ordering::Greater {
        return Err("That factorial is too big to show (500! at most).".into());
    }
    let mut r = one();
    for i in 2..=n.to_i64().unwrap_or(0) {
        r = r.mul(&Big::from_i64(i));
    }
    Ok(whole(r))
}

fn floor_div(n: &Big, d: &Big) -> Big {
    if !n.is_neg() {
        n.div(d)
    } else {
        n.neg().add(d).sub(&one()).div(d).neg()
    }
}

/// The whole k-th root of x (x >= 0), rounded down.
fn int_root(x: &Big, k: u64) -> Big {
    if x.compare(&Big::from_i64(2)) == Ordering::Less {
        return x.clone();
    }
    let (mut lo, mut hi) = (Big::zero(), one());
    let two = Big::from_i64(2);
    while hi.pow(k).compare(x) != Ordering::Greater {
        hi = hi.mul(&two);
    }
    while lo.compare(&hi.sub(&one())) == Ordering::Less {
        let m = lo.add(&hi).div(&two);
        if m.pow(k).compare(x) != Ordering::Greater {
            lo = m;
        } else {
            hi = m;
        }
    }
    lo
}

fn exact_root(a: &V, k: u64) -> Option<V> {
    let E(n, d) = a else { return None };
    if n.is_neg() {
        return None;
    }
    let (rn, rd) = (int_root(n, k), int_root(d, k));
    (rn.pow(k) == *n && rd.pow(k) == *d).then(|| frac(rn, rd).ok()).flatten()
}

fn round_to(a: &V, places: f64) -> R<V> {
    let p = js::round(if places.is_nan() || places == 0.0 { 0.0 } else { places }).clamp(-20.0, 20.0) as i64;
    match a {
        F(f) => {
            let s = 10f64.powi(p as i32);
            Ok(F(js::round(f * s) / s))
        }
        E(n, d) => {
            let scale = pow10(p.unsigned_abs() as usize);
            let E(sn, sd) = (if p >= 0 { frac(n.mul(&scale), d.clone())? } else { frac(n.clone(), d.mul(&scale))? }) else { unreachable!() };
            let two = Big::from_i64(2);
            let twice = two.mul(&sn).add(&if sn.is_neg() { sd.neg() } else { sd.clone() }).div(&two.mul(&sd));
            if p >= 0 {
                frac(twice, scale)
            } else {
                Ok(whole(twice.mul(&scale)))
            }
        }
    }
}

/// Math functions on decimals: a result that isn't finite has no real answer.
fn real(f: f64) -> R<V> {
    if f.is_finite() {
        Ok(F(f))
    } else {
        Err("That has no real answer.".into())
    }
}

fn call(name: &str, args: &[V]) -> R<V> {
    let a = &args[0];
    let x = to_float(a);
    let deg = |v: f64| v * std::f64::consts::PI / 180.0;
    match name {
        "sqrt" => {
            if x < 0.0 {
                return Err("A negative number has no real square root.".into());
            }
            Ok(exact_root(a, 2).unwrap_or(F(x.sqrt())))
        }
        "cbrt" => Ok(exact_root(a, 3).unwrap_or(F(x.cbrt()))),
        "abs" => Ok(match a {
            E(n, d) => E(n.abs(), d.clone()),
            F(f) => F(f.abs()),
        }),
        "round" => round_to(a, args.get(1).map(to_float).unwrap_or(0.0)),
        "floor" => Ok(match a {
            E(n, d) => whole(floor_div(n, d)),
            F(f) => F(f.floor()),
        }),
        "ceil" => Ok(match a {
            E(n, d) => whole(floor_div(&n.neg(), d).neg()),
            F(f) => F(f.ceil()),
        }),
        "sin" => real(x.sin()),
        "cos" => real(x.cos()),
        "tan" => real(x.tan()),
        "asin" => real(x.asin()),
        "acos" => real(x.acos()),
        "atan" => real(x.atan()),
        "sind" => real(deg(x).sin()),
        "cosd" => real(deg(x).cos()),
        "tand" => real(deg(x).tan()),
        "ln" => real(x.ln()),
        "log" | "log10" => real(x.log10()),
        "log2" => real(x.log2()),
        "exp" => real(x.exp()),
        "min" => Ok(args.iter().skip(1).fold(a.clone(), |m, y| if to_float(y) < to_float(&m) { y.clone() } else { m })),
        "max" => Ok(args.iter().skip(1).fold(a.clone(), |m, y| if to_float(y) > to_float(&m) { y.clone() } else { m })),
        "sum" | "avg" => {
            let mut t = a.clone();
            for y in &args[1..] {
                t = add(&t, y)?;
            }
            if name == "avg" {
                div(&t, &whole(Big::from_i64(args.len() as i64)))
            } else {
                Ok(t)
            }
        }
        // Every JavaScript object has a constructor: Object(x) gives an exact number back as it is.
        "constructor" => match a {
            E(..) => Ok(a.clone()),
            F(_) => Err("Cannot mix BigInt and other types, use explicit conversions".into()),
        },
        _ => unreachable!(),
    }
}

fn constant(w: &str) -> Option<f64> {
    match w {
        "pi" | "π" => Some(std::f64::consts::PI),
        "e" => Some(std::f64::consts::E),
        "tau" => Some(2.0 * std::f64::consts::PI),
        _ => None,
    }
}

// ---------------------------------------------------------------- the parser

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(String),
    Word(String),
    Op(char),
}

impl Tok {
    fn text(&self) -> String {
        match self {
            Tok::Num(s) | Tok::Word(s) => s.clone(),
            Tok::Op(c) => c.to_string(),
        }
    }
}

/// /[a-zπ]/i as JavaScript reads it: ASCII letters, and the letters whose capital is Π.
fn word_char(c: char) -> bool {
    c.is_ascii_alphabetic() || matches!(c, 'π' | 'Π' | 'ϖ')
}

fn tokens(src: &str) -> R<Vec<Tok>> {
    let s: Vec<char> = src.chars().collect();
    let mut out = vec![];
    let mut i = 0;
    while i < s.len() {
        let c = s[i];
        if js::is_js_space(c) {
            i += 1;
            continue;
        }
        // ^(?:\d+(?:\.\d*)?|\.\d+)(?:e[+-]?\d+)?
        let digits_from = |j: usize| (j..s.len()).take_while(|&k| s[k].is_ascii_digit()).count();
        let mut j = i;
        let lead = digits_from(j);
        let mut is_num = false;
        if lead > 0 {
            j += lead;
            is_num = true;
            if s.get(j) == Some(&'.') {
                j += 1;
                j += digits_from(j);
            }
        } else if c == '.' && digits_from(i + 1) > 0 {
            j = i + 1 + digits_from(i + 1);
            is_num = true;
        }
        if is_num {
            if matches!(s.get(j), Some('e' | 'E')) {
                let mut k = j + 1;
                if matches!(s.get(k), Some('+' | '-')) {
                    k += 1;
                }
                let n = digits_from(k);
                if n > 0 {
                    j = k + n;
                }
            }
            out.push(Tok::Num(s[i..j].iter().collect()));
            i = j;
            continue;
        }
        if (c == 'x' || c == 'X') && !s.get(i + 1).is_some_and(|n| n.is_ascii_alphabetic()) {
            out.push(Tok::Op('*'));
            i += 1;
            continue;
        }
        if word_char(c) {
            let mut j = i;
            while j < s.len() && word_char(s[j]) {
                j += 1;
            }
            while j < s.len() && s[j].is_ascii_digit() {
                j += 1;
            }
            out.push(Tok::Word(s[i..j].iter().collect::<String>().to_lowercase()));
            i = j;
            continue;
        }
        if c == '*' && s.get(i + 1) == Some(&'*') {
            out.push(Tok::Op('^'));
            i += 2;
            continue;
        }
        let mapped = match c {
            '×' | '·' => Some('*'),
            '÷' => Some('/'),
            '−' => Some('-'),
            c if "+-*/^%!(),;".contains(c) => Some(c),
            _ => None,
        };
        match mapped {
            Some(m) => {
                out.push(Tok::Op(m));
                i += 1;
            }
            None => return Err(format!("I can't read \"{c}\" in that sum.")),
        }
    }
    Ok(out)
}

struct P {
    tk: Vec<Tok>,
    pos: usize,
    depth: usize,
}

impl P {
    fn peek(&self) -> Option<&Tok> {
        self.tk.get(self.pos)
    }
    fn is_op(&self, v: char) -> bool {
        self.peek() == Some(&Tok::Op(v))
    }
    fn expect(&mut self, v: char) -> R<()> {
        if !self.is_op(v) {
            return Err(format!("I expected \"{v}\" in that sum."));
        }
        self.pos += 1;
        Ok(())
    }
    fn expression(&mut self) -> R<V> {
        let mut v = self.term()?;
        while self.is_op('+') || self.is_op('-') {
            let plus = self.is_op('+');
            self.pos += 1;
            let r = self.term()?;
            v = settle(if plus { add(&v, &r)? } else { sub(&v, &r)? });
        }
        Ok(v)
    }
    fn term(&mut self) -> R<V> {
        let mut v = self.unary()?;
        loop {
            if self.is_op('*') || self.is_op('/') {
                let times = self.is_op('*');
                self.pos += 1;
                let r = self.unary()?;
                v = settle(if times { mul(&v, &r)? } else { div(&v, &r)? });
                continue;
            }
            if self.peek() == Some(&Tok::Word("mod".into())) {
                self.pos += 1;
                let r = self.unary()?;
                v = settle(modulo(&v, &r)?);
                continue;
            }
            // 2(3+4) and 2pi: a number right before a bracket or a name multiplies.
            let implicit = match self.peek() {
                Some(Tok::Op('(')) | Some(Tok::Num(_)) => true,
                Some(Tok::Word(w)) => w != "mod",
                _ => false,
            };
            if implicit {
                let r = self.unary()?;
                v = settle(mul(&v, &r)?);
                continue;
            }
            return Ok(v);
        }
    }
    fn unary(&mut self) -> R<V> {
        if self.is_op('-') {
            self.pos += 1;
            return Ok(neg(&self.unary()?));
        }
        if self.is_op('+') {
            self.pos += 1;
            return self.unary();
        }
        self.power()
    }
    fn power(&mut self) -> R<V> {
        let b = self.postfix()?;
        if self.is_op('^') {
            self.pos += 1;
            let e = self.unary()?;
            return Ok(settle(pow(&b, &e)?));
        }
        Ok(b)
    }
    fn postfix(&mut self) -> R<V> {
        let mut v = self.atom()?;
        loop {
            if self.is_op('!') {
                self.pos += 1;
                v = factorial(&v)?;
                continue;
            }
            if self.is_op('%') {
                self.pos += 1;
                v = div(&v, &whole(Big::from_i64(100)))?;
                continue;
            }
            return Ok(v);
        }
    }
    fn atom(&mut self) -> R<V> {
        let Some(t) = self.tk.get(self.pos).cloned() else { return Err("That sum stops too soon.".into()) };
        self.pos += 1;
        match t {
            Tok::Num(s) => parse_number(&s),
            Tok::Op('(') => {
                self.depth += 1;
                if self.depth > 100 {
                    return Err("Too many brackets.".into());
                }
                let v = self.expression()?;
                self.expect(')')?;
                self.depth -= 1;
                Ok(v)
            }
            Tok::Word(w) => {
                if FUNC_NAMES.contains(&w.as_str()) || w == "constructor" {
                    self.expect('(')?;
                    let mut args = vec![self.expression()?];
                    while self.is_op(',') || self.is_op(';') {
                        self.pos += 1;
                        args.push(self.expression()?);
                    }
                    self.expect(')')?;
                    return call(&w, &args);
                }
                if let Some(c) = constant(&w) {
                    return Ok(F(c));
                }
                Err(format!("I don't know \"{w}\" in a sum. I know + - × ÷ ^ % !, brackets, {}, pi and e.", FUNC_NAMES.join(", ")))
            }
            Tok::Op(c) => Err(format!("I didn't expect \"{c}\" there.")),
        }
    }
}

/// /(\d),(?=\d{3}(?!\d))/g with "$1": commas between thousands taken out.
fn drop_thousands(src: &str) -> String {
    let s: Vec<char> = src.chars().collect();
    let d = |k: usize| s.get(k).is_some_and(char::is_ascii_digit);
    let mut out = String::new();
    for (i, &c) in s.iter().enumerate() {
        if c == ',' && i > 0 && d(i - 1) && d(i + 1) && d(i + 2) && d(i + 3) && !d(i + 4) {
            continue;
        }
        out.push(c);
    }
    out
}

fn re(p: &str) -> regex::Regex {
    regex::Regex::new(p).expect("a valid pattern")
}

/// evaluate: the sum's value.
pub fn evaluate(expr: Option<&Value>) -> R<V> {
    let mut src = js::trim(&if js::truthy(expr) { expr.map(js_value).unwrap_or_default() } else { String::new() }).to_string();
    if src.is_empty() {
        return Err("There was no sum to work out.".into());
    }
    if js::len16(&src) > 2000 {
        return Err("That sum is too long (2,000 characters at most).".into());
    }
    if !re(r"[A-Za-z][\t\n\v\f\r \u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}]*\(").is_match(&src) {
        src = drop_thousands(&src);
    }
    let sp = r"[\t\n\v\f\r \u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}]*";
    src = re(&format!(r"([0-9]){sp}%{sp}[oO][fF](?-u:\b)")).replace_all(&src, "$1%*").into_owned();
    src = re(r"(?-u:\b)[mM][oO][dD](?-u:\b)").replace_all(&src, " mod ").into_owned();
    let mut p = P { tk: tokens(&src)?, pos: 0, depth: 0 };
    let v = p.expression()?;
    if let Some(t) = p.tk.get(p.pos) {
        return Err(format!("I didn't expect \"{}\" there.", t.text()));
    }
    Ok(v)
}

// ---------------------------------------------------------------- how numbers are written (JavaScript's ways)

/// The shortest digits that read back as x (x finite, above 0), and the place of the decimal point (x = 0.digits × 10^n).
fn shortest(x: f64) -> (String, i32) {
    let s = format!("{x:e}");
    let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
    (m.replace('.', ""), e.parse::<i32>().unwrap_or(0) + 1)
}

/// Number.prototype.toString().
pub fn js_number(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x == 0.0 {
        return "0".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    let sign = if x < 0.0 { "-" } else { "" };
    let (d, n) = shortest(x.abs());
    let k = d.len() as i32;
    let body = if k <= n && n <= 21 {
        format!("{d}{}", "0".repeat((n - k) as usize))
    } else if 0 < n && n <= 21 {
        format!("{}.{}", &d[..n as usize], &d[n as usize..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{d}", "0".repeat((-n) as usize))
    } else {
        exp_form(&d, n - 1)
    };
    format!("{sign}{body}")
}

fn exp_form(d: &str, e: i32) -> String {
    let rest = &d[1..];
    format!("{}{}{}e{}{}", &d[..1], if rest.is_empty() { "" } else { "." }, rest, if e >= 0 { "+" } else { "-" }, e.abs())
}

/// Number.prototype.toExponential() with no digits asked: as many as it takes.
fn js_exponential(x: f64) -> String {
    if !x.is_finite() {
        return js_number(x);
    }
    if x == 0.0 {
        return "0e+0".into();
    }
    let (d, n) = shortest(x.abs());
    format!("{}{}", if x < 0.0 { "-" } else { "" }, exp_form(&d, n - 1))
}

/// Number(x.toPrecision(p)): x rounded to p significant digits, a tie away from zero as toPrecision does.
pub fn round_sig(x: f64, p: usize) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    // Every double's exact decimal value has under 800 digits.
    let s = format!("{:.800e}", x.abs());
    let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
    let mut e: i32 = e.parse().unwrap_or(0);
    let all: Vec<u8> = m.bytes().filter(|b| b.is_ascii_digit()).collect();
    let mut keep: Vec<u8> = all[..p].to_vec();
    if all[p] >= b'5' {
        let mut i = p;
        loop {
            if i == 0 {
                keep.insert(0, b'1');
                keep.pop();
                e += 1;
                break;
            }
            i -= 1;
            if keep[i] == b'9' {
                keep[i] = b'0';
            } else {
                keep[i] += 1;
                break;
            }
        }
    }
    let digits = String::from_utf8(keep).unwrap_or_default();
    let v: f64 = format!("{digits}e{}", e - (p as i32 - 1)).parse().unwrap_or(f64::NAN);
    if x < 0.0 {
        -v
    } else {
        v
    }
}

/// groups: 12345 → 12,345 (only past four digits).
fn groups(int: &str) -> String {
    if js::len16(int) <= 4 || !int.bytes().all(|b| b.is_ascii_digit()) {
        return int.to_string();
    }
    let mut out = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn plain(n: f64) -> String {
    if n.abs() >= 1e21 || (n.abs() < 1e-6 && n != 0.0) {
        return js_exponential(n).replace("e+", " × 10^").replace("e-", " × 10^-");
    }
    let s = js_number(n);
    let (i, d) = match s.split_once('.') {
        Some((i, d)) => (i.to_string(), d.to_string()),
        None => (s.clone(), String::new()),
    };
    let int = match i.strip_prefix('-') {
        Some(rest) => format!("-{}", groups(rest)),
        None => groups(&i),
    };
    format!("{int}{}", if d.is_empty() { String::new() } else { format!(".{d}") })
}

/// show: how an answer is written (text, exact, the fraction when it isn't a plain decimal).
pub fn show(v: &V) -> R<(String, bool, Option<String>)> {
    match v {
        F(f) => {
            if !f.is_finite() {
                return Err("That has no finite answer.".into());
            }
            Ok((plain(round_sig(*f, 15)), false, None))
        }
        E(n, d0) => {
            let (two, five) = (Big::from_i64(2), Big::from_i64(5));
            let mut d = d0.clone();
            let (mut twos, mut fives) = (0usize, 0usize);
            while d.rem(&two).is_zero() {
                d = d.div(&two);
                twos += 1;
            }
            while d.rem(&five).is_zero() {
                d = d.div(&five);
                fives += 1;
            }
            if d == one() {
                let places = twos.max(fives);
                let scaled = n.mul(&pow10(places)).div(d0);
                let s = format!("{:0>width$}", scaled.abs().to_string(), width = places + 1);
                let (int, dec) = s.split_at(s.len() - places);
                return Ok((format!("{}{}{}", if scaled.is_neg() { "-" } else { "" }, groups(int), if dec.is_empty() { String::new() } else { format!(".{dec}") }), true, None));
            }
            let f = n.to_f64() / d0.to_f64();
            Ok((plain(round_sig(f, 15)), false, Some(format!("{n}/{d0}"))))
        }
    }
}

// ---------------------------------------------------------------- units

const U: &[(&str, f64, &str)] = &[
    ("length", 1.0, "m metre metres meter meters"),
    ("length", 1000.0, "km kilometre kilometres kilometer kilometers"),
    ("length", 0.01, "cm centimetre centimetres centimeter centimeters"),
    ("length", 0.001, "mm millimetre millimetres millimeter millimeters"),
    ("length", 0.0254, "in inch inches \""),
    ("length", 0.3048, "ft foot feet '"),
    ("length", 0.9144, "yd yard yards"),
    ("length", 1609.344, "mi mile miles"),
    ("length", 1852.0, "nmi nautical_mile nautical_miles"),
    ("mass", 1.0, "kg kilogram kilograms kilo kilos"),
    ("mass", 0.001, "g gram grams"),
    ("mass", 1e-6, "mg milligram milligrams"),
    ("mass", 1000.0, "t tonne tonnes metric_ton"),
    ("mass", 0.45359237, "lb lbs pound pounds"),
    ("mass", 0.028349523125, "oz ounce ounces"),
    ("mass", 6.35029318, "st stone stones"),
    ("volume", 1.0, "l litre litres liter liters"),
    ("volume", 0.001, "ml millilitre millilitres milliliter milliliters"),
    ("volume", 1000.0, "m3 cubic_metre cubic_meter"),
    ("volume", 3.785411784, "gal gallon gallons us_gallon"),
    ("volume", 4.54609, "imp_gallon imperial_gallon uk_gallon"),
    ("volume", 0.946352946, "qt quart quarts"),
    ("volume", 0.473176473, "pt pint pints"),
    ("volume", 0.2365882365, "cup cups"),
    ("volume", 0.0295735295625, "floz fl_oz fluid_ounce fluid_ounces"),
    ("volume", 0.01478676478125, "tbsp tablespoon tablespoons"),
    ("volume", 0.00492892159375, "tsp teaspoon teaspoons"),
    ("area", 1.0, "m2 sq_m square_metre square_metres square_meter square_meters"),
    ("area", 1e6, "km2 sq_km square_kilometre square_kilometres"),
    ("area", 0.09290304, "ft2 sq_ft square_foot square_feet"),
    ("area", 4046.8564224, "acre acres"),
    ("area", 10000.0, "ha hectare hectares"),
    ("area", 2589988.110336, "mi2 sq_mi square_mile square_miles"),
    ("area", 0.00064516, "in2 sq_in square_inch square_inches"),
    ("speed", 1.0, "m/s mps metres_per_second"),
    ("speed", 1.0 / 3.6, "km/h kmh kph kilometres_per_hour"),
    ("speed", 0.44704, "mph miles_per_hour"),
    ("speed", 0.514444, "kn knot knots"),
    ("time", 1.0, "s sec second seconds"),
    ("time", 60.0, "min minute minutes"),
    ("time", 3600.0, "h hr hour hours"),
    ("time", 86400.0, "day days"),
    ("time", 604800.0, "week weeks"),
    ("time", 31557600.0, "year years yr"),
    ("time", 0.001, "ms millisecond milliseconds"),
    ("data", 1.0, "b byte bytes"),
    ("data", 1000.0, "kb kilobyte kilobytes"),
    ("data", 1e6, "mb megabyte megabytes"),
    ("data", 1e9, "gb gigabyte gigabytes"),
    ("data", 1e12, "tb terabyte terabytes"),
    ("data", 1024.0, "kib kibibyte"),
    ("data", 1048576.0, "mib mebibyte"),
    ("data", 1073741824.0, "gib gibibyte"),
    ("data", 1099511627776.0, "tib tebibyte"),
    ("data", 0.125, "bit bits"),
    ("energy", 1.0, "j joule joules"),
    ("energy", 1000.0, "kj kilojoule kilojoules"),
    ("energy", 4184.0, "kcal calorie calories food_calorie"),
    ("energy", 3.6e6, "kwh kilowatt_hour kilowatt_hours"),
    ("energy", 1055.05585262, "btu"),
    ("pressure", 1.0, "pa pascal pascals"),
    ("pressure", 1000.0, "kpa kilopascal"),
    ("pressure", 100000.0, "bar bars"),
    ("pressure", 6894.757293168, "psi"),
    ("pressure", 101325.0, "atm atmosphere atmospheres"),
    ("power", 1.0, "w watt watts"),
    ("power", 1000.0, "kw kilowatt kilowatts"),
    ("power", 745.69987158227, "hp horsepower"),
];

/// UNITS.get: (kind, size).
fn unit(key: &str) -> Option<(&'static str, f64)> {
    U.iter().find(|(_, _, names)| names.split(' ').any(|n| n.to_lowercase() == key)).map(|(k, s, _)| (*k, *s))
}

/// TEMP[key]: 'c', 'f' or 'k'; '?' for a name every JavaScript object has (found, but none of the three).
fn temp(key: &str) -> Option<char> {
    match key {
        "c" | "celsius" | "°c" | "centigrade" => Some('c'),
        "f" | "fahrenheit" | "°f" => Some('f'),
        "k" | "kelvin" => Some('k'),
        "constructor" | "__proto__" => Some('?'),
        _ => None,
    }
}

fn unit_key(u: &str) -> String {
    let s = js::trim(u).to_lowercase();
    let s = re(r"^degrees?[\t\n\v\f\r \u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}]+").replace(&s, "").into_owned();
    let sp = r"[\t\n\v\f\r \u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}]+";
    let s = re(&format!("{sp}per{sp}")).replace_all(&s, "/").replace('²', "2").replace('³', "3");
    re(sp).replace_all(&s, "_").into_owned()
}

fn unit_kinds() -> String {
    let mut kinds: Vec<&str> = vec![];
    for (k, _, _) in U {
        if !kinds.contains(k) {
            kinds.push(k);
        }
    }
    kinds.push("temperature");
    kinds.join(", ")
}

/// convert: an amount from one unit to another.
pub fn convert(value: &Value, from: &str, to: &str) -> R<f64> {
    let (a, b) = (unit_key(from), unit_key(to));
    let v = match value {
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        other => to_float(&evaluate(Some(&Value::String(js::string(Some(other)))))?),
    };
    if temp(&a).is_some() || temp(&b).is_some() {
        let (Some(ta), Some(tb)) = (temp(&a), temp(&b)) else {
            return Err(format!("I can't turn {from} into {to}: only one of them is a temperature."));
        };
        let c = match ta {
            'c' => v,
            'f' => ((v - 32.0) * 5.0) / 9.0,
            _ => v - 273.15,
        };
        let out = match tb {
            'c' => c,
            'f' => (c * 9.0) / 5.0 + 32.0,
            _ => c + 273.15,
        };
        return Ok(round_sig(out, 12));
    }
    let know = |u: &str| format!("I don't know the unit \"{u}\". I know {} units, like km, lb, cup, mph, GB, kWh.", unit_kinds());
    let ua = unit(&a).ok_or_else(|| know(from))?;
    let ub = unit(&b).ok_or_else(|| know(to))?;
    if ua.0 != ub.0 {
        return Err(format!("I can't turn {from} ({}) into {to} ({}).", ua.0, ub.0));
    }
    Ok(round_sig((v * ua.1) / ub.1, 12))
}

// ---------------------------------------------------------------- the tool

fn given(args: &Value, k: &str) -> Option<Value> {
    args.get(k).filter(|v| !v.is_null()).cloned()
}

/// calculatorTool's run: `on` is the calculator's switch.
pub fn run(args: &Value, on: bool) -> R<String> {
    if !on {
        return Ok(OFF.into());
    }
    let (sum, value) = (given(args, "sum"), given(args, "value"));
    let (from, to) = (args.get("from"), args.get("to"));
    if js::truthy(from) && js::truthy(to) {
        let amount = value.clone().or(sum.clone()).unwrap_or(Value::String("1".into()));
        let (f, t) = (js::string(from), js::string(to));
        let out = convert(&amount, &f, &t)?;
        let shown = value.or(sum).map(|v| js_value(&v)).unwrap_or_else(|| "1".into());
        return Ok(format!("{shown} {f} = {} {t} (worked out by the calculator; give this number as it is).", plain(out)));
    }
    let expr = sum.or(value);
    if let Some(e) = expr.as_ref().and_then(Value::as_str) {
        if js::trim(e).starts_with('[') {
            return Err("Give one sum at a time.".into());
        }
        if let Some(r) = date_sum(e) {
            return r;
        }
    }
    let (text, exact, fraction) = show(&evaluate(expr.as_ref())?)?;
    let said = js::trim(&expr.as_ref().map(js_value).unwrap_or_else(|| "undefined".into())).to_string();
    let exactly = fraction.filter(|f| js::len16(f) < 40).map(|f| format!(" (exactly {f})")).unwrap_or_default();
    Ok(format!("{said} = {}{text}{exactly} (worked out by the calculator; give this number as it is).", if exact { "" } else { "about " }))
}

// ---------------------------------------------------------------- dates (Lightsmith's own, Models issue 189)

/// Days since 1970-01-01 for a day of the Gregorian calendar (Howard Hinnant's days_from_civil).
fn day_number(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// The day for a day number (civil_from_days), as 2026-12-08.
fn day_text(z: i64) -> String {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

fn weekday(z: i64) -> &'static str {
    ["Thursday", "Friday", "Saturday", "Sunday", "Monday", "Tuesday", "Wednesday"][z.rem_euclid(7) as usize]
}

/// A real day, or why not.
fn day_of(y: i64, m: i64, d: i64, said: &str) -> R<i64> {
    let n = day_number(y, m, d);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || day_text(n) != format!("{y:04}-{m:02}-{d:02}") {
        return Err(format!("{said} isn't a real date."));
    }
    Ok(n)
}

const DATE_HOW: &str = "With dates I can add or take away days (2026-12-08 + 21 days, 2026-12-08 - 2 weeks) or count the days between two dates (2027-01-27 - 2026-01-27).";

/// A sum with a date in it, written as 2026-12-08 (also date("2026-12-08"), date(2026, 12, 8), "days", "weeks", and
/// Python's .days): a day plus or minus days, or the days between two days. None when the sum has no date, so a date is
/// never read as a subtraction (2026-11-07 is not 2026 - 11 - 7).
fn date_sum(src: &str) -> Option<R<String>> {
    let iso = re(r"(?i)\bdate\s*\(\s*[\x22']?(\d{4})-(\d{1,2})-(\d{1,2})[\x22']?\s*\)|[\x22']?\b(\d{4})-(\d{1,2})-(\d{1,2})\b(?:[ T]\d{1,2}:\d{2}(?::\d{2})?)?[\x22']?");
    let parts = re(r"(?i)\bdate\s*\(\s*(\d{4})\s*,\s*(\d{1,2})\s*,\s*(\d{1,2})\s*\)");
    if !iso.is_match(src) && !parts.is_match(src) {
        return None;
    }
    Some(date_work(src, &iso, &parts))
}

fn date_work(src: &str, iso: &regex::Regex, parts: &regex::Regex) -> R<String> {
    let said = js::trim(src).to_string();
    // Each date becomes a marker, D0, D1...: its day number is kept aside.
    let mut days: Vec<i64> = Vec::new();
    let mut bad: Option<String> = None;
    let mut mark = |c: &regex::Captures| {
        let at = if c.get(1).is_some() { 1 } else { 4 };
        let n = |i: usize| c.get(at + i).map_or(0, |m| m.as_str().parse::<i64>().unwrap_or(0));
        match day_of(n(0), n(1), n(2), js::trim(&c[0])) {
            Ok(d) => days.push(d),
            Err(e) => bad = bad.clone().or(Some(e)),
        }
        format!(" D{} ", days.len().max(1) - 1)
    };
    let t = parts.replace_all(&said, |c: &regex::Captures| mark(c)).into_owned();
    let t = iso.replace_all(&t, |c: &regex::Captures| mark(c)).into_owned();
    if let Some(e) = bad {
        return Err(e);
    }
    // Python's (a - b).days, and "N days" or "N weeks" after a number.
    let t = re(r"\)\s*\.\s*days\b").replace_all(&t, ")").into_owned();
    let t = re(r"(?i)\b(weeks?|wks?)\b").replace_all(&t, "*7").into_owned();
    let t = re(r"(?i)\b(days?|d)\b").replace_all(&t, "").into_owned();
    // Split at + and - outside brackets; brackets round the whole sum go.
    let mut t = js::trim(&t).to_string();
    while t.starts_with('(') && t.ends_with(')') && balanced(&t[1..t.len() - 1]) {
        t = js::trim(&t[1..t.len() - 1]).to_string();
    }
    let mut terms: Vec<(i64, String)> = Vec::new();
    let (mut depth, mut cur, mut sign) = (0i32, String::new(), 1i64);
    for ch in t.chars() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if depth == 0 && (ch == '+' || ch == '-') && !js::trim(&cur).is_empty() {
            terms.push((sign, js::trim(&cur).to_string()));
            cur.clear();
            sign = if ch == '-' { -1 } else { 1 };
        } else if depth == 0 && (ch == '+' || ch == '-') {
            sign *= if ch == '-' { -1 } else { 1 };
        } else {
            cur.push(ch);
        }
    }
    if !js::trim(&cur).is_empty() {
        terms.push((sign, js::trim(&cur).to_string()));
    }
    let (mut date_sign, mut base, mut count, mut add) = (0i64, 0i64, 0usize, Big::zero());
    for (sg, term) in &terms {
        let mut term = term.clone();
        while term.starts_with('(') && term.ends_with(')') && balanced(&term[1..term.len() - 1]) {
            term = js::trim(&term[1..term.len() - 1]).to_string();
        }
        let term = &term;
        if let Some(i) = term.strip_prefix('D').and_then(|n| n.parse::<usize>().ok()) {
            count += 1;
            date_sign += sg;
            base += sg * days[i];
        } else {
            if term.contains('D') {
                return Err(format!("I read the dates in that sum, but not how they go together. {DATE_HOW}"));
            }
            let v = evaluate(Some(&Value::String(term.clone()))).map_err(|e| format!("{e} {DATE_HOW}"))?;
            let n = match &v {
                E(n, d) if *d == one() => n.clone(),
                _ => return Err(format!("Days must be whole numbers. {DATE_HOW}")),
            };
            add = if *sg < 0 { add.sub(&n) } else { add.add(&n) };
        }
    }
    let Some(add) = add.to_i64().filter(|a| a.abs() < 3_650_000) else { return Err(format!("That is too many days. {DATE_HOW}")) };
    let tail = "(worked out by the calculator; give this as it is).";
    match (count, date_sign) {
        (1, 1) => {
            let d = base + add;
            Ok(format!("{said} = {} ({}) {tail}", day_text(d), weekday(d)))
        }
        (2, 0) if add == 0 => {
            let n = base;
            Ok(format!("{said} = {} day{} {tail}", js_number(n as f64), if n.abs() == 1 { "" } else { "s" }))
        }
        _ => Err(format!("I read the dates in that sum, but not how they go together. {DATE_HOW}")),
    }
}

fn balanced(s: &str) -> bool {
    let mut d = 0i32;
    for c in s.chars() {
        match c {
            '(' => d += 1,
            ')' => {
                d -= 1;
                if d < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    d == 0
}

/// String(v) with JavaScript's own number text.
fn js_value(v: &Value) -> String {
    match v {
        Value::Number(n) => js_number(n.as_f64().unwrap_or(f64::NAN)),
        Value::Array(a) => a.iter().map(|x| if x.is_null() { String::new() } else { js_value(x) }).collect::<Vec<_>>().join(","),
        other => js::string(Some(other)),
    }
}

/// The tool's summary line.
pub fn summary(args: &Value) -> String {
    let (sum, value) = (given(args, "sum"), given(args, "value"));
    if js::truthy(args.get("from")) && js::truthy(args.get("to")) {
        return format!("convert: {} {} to {}", value.map(|v| js_value(&v)).unwrap_or_default(), js::string(args.get("from")), js::string(args.get("to")));
    }
    format!("calculate: {}", js::slice(&sum.or(value).map(|v| js_value(&v)).unwrap_or_default(), 80))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn calc(s: &str) -> String {
        match run(&json!({ "sum": s }), true) {
            Ok(t) => t.trim_end_matches(" (worked out by the calculator; give this number as it is).").to_string(),
            Err(e) => format!("Error: {e}"),
        }
    }

    #[test]
    fn sums_come_out_as_calc_js_writes_them() {
        assert_eq!(calc("0.1 + 0.2"), "0.1 + 0.2 = 0.3");
        assert_eq!(calc("(1299.99 * 0.13) + 15"), "(1299.99 * 0.13) + 15 = 183.9987");
        assert_eq!(calc("15% of 80"), "15% of 80 = 12");
        assert_eq!(calc("2^64"), "2^64 = 18,446,744,073,709,551,616");
        assert_eq!(calc("2^3^2"), "2^3^2 = 512");
        assert_eq!(calc("1,234,567 + 1"), "1,234,567 + 1 = 1,234,568");
        assert_eq!(calc("1234"), "1234 = 1234");
        assert_eq!(calc("22/7"), "22/7 = about 3.14285714285714 (exactly 22/7)");
        assert_eq!(calc("round(22/7, 3)"), "round(22/7, 3) = 3.143");
        assert_eq!(calc("round(-2.5)"), "round(-2.5) = -3");
        assert_eq!(calc("round(1234.5, -2)"), "round(1234.5, -2) = 1200");
        assert_eq!(calc("sqrt(2)"), "sqrt(2) = about 1.4142135623731");
        assert_eq!(calc("sqrt(16/9)"), "sqrt(16/9) = about 1.33333333333333 (exactly 4/3)");
        assert_eq!(calc("2pi"), "2pi = about 6.28318530717959");
        assert_eq!(calc("3 x 4"), "3 x 4 = 12");
        assert_eq!(calc("7 mod 3"), "7 mod 3 = 1");
        assert_eq!(calc("-7 mod 3"), "-7 mod 3 = -1");
        assert_eq!(calc("5!"), "5! = 120");
        assert_eq!(calc("floor(-7/2)"), "floor(-7/2) = -4");
        assert_eq!(calc("ceil(-7/2)"), "ceil(-7/2) = -3");
        assert_eq!(calc("avg(1, 2, 4)"), "avg(1, 2, 4) = about 2.33333333333333 (exactly 7/3)");
        assert_eq!(calc("min(3; 1; 2)"), "min(3; 1; 2) = 1");
        assert_eq!(calc("1e400"), "Error: That has no finite answer.");
        assert_eq!(calc("1/3e30"), "1/3e30 = about 3.33333333333333 × 10^-31 (exactly 1/3000000000000000000000000000000)");
        assert_eq!(calc("10^25"), "10^25 = 10,000,000,000,000,000,000,000,000");
        assert_eq!(calc("2^0.5 * 1e22"), "2^0.5 * 1e22 = about 1.4142135623731 × 10^22");
        assert_eq!(calc("constructor(6)"), "constructor(6) = 6");
        assert_eq!(calc("1/0"), "Error: That divides by zero.");
        assert_eq!(calc("sqrt(-1)"), "Error: A negative number has no real square root.");
        assert_eq!(calc("(-8)^(1/3)"), "Error: That power has no real answer (a negative number to a fraction).");
        assert_eq!(calc("asin(2)"), "Error: That has no real answer.");
        assert_eq!(calc("1.5!"), "Error: Factorial (!) needs a whole number of 0 or more.");
        assert_eq!(calc("2 $ 3"), "Error: I can't read \"$\" in that sum.");
        assert_eq!(calc("foo(2)"), "Error: I don't know \"foo\" in a sum. I know + - × ÷ ^ % !, brackets, sqrt, cbrt, abs, round, floor, ceil, sin, cos, tan, asin, acos, atan, sind, cosd, tand, ln, log, log10, log2, exp, min, max, avg, sum, pi and e.");
        assert_eq!(calc("(1"), "Error: I expected \")\" in that sum.");
        assert_eq!(calc("1 +"), "Error: That sum stops too soon.");
        assert_eq!(calc("1 )"), "Error: I didn't expect \")\" there.");
        assert_eq!(calc("constructor"), "Error: I expected \"(\" in that sum.");
        assert_eq!(calc(""), "Error: There was no sum to work out.");
        // Answers taken from Bob's own calc.js.
        let node = [
            ("constructor(sqrt(2))", "Error: Cannot mix BigInt and other types, use explicit conversions"),
            ("sin(1)", "sin(1) = about 0.841470984807897"),
            ("ln(10)", "ln(10) = about 2.30258509299405"),
            ("2^-3", "2^-3 = 0.125"),
            ("0^-1", "Error: That divides by zero."),
            ("30!", "30! = 265,252,859,812,191,058,636,308,480,000,000"),
            ("cbrt(-27)", "cbrt(-27) = about -3"),
            ("3.5e-8 * 2", "3.5e-8 * 2 = 0.00000007"),
            ("1e21+1", "1e21+1 = 1,000,000,000,000,000,000,001"),
            ("12,34", "Error: I didn't expect \",\" there."),
            ("50 % of 3", "50 % of 3 = 1.5"),
            ("Πx2", "Error: I don't know \"πx2\" in a sum. I know + - × ÷ ^ % !, brackets, sqrt, cbrt, abs, round, floor, ceil, sin, cos, tan, asin, acos, atan, sind, cosd, tand, ln, log, log10, log2, exp, min, max, avg, sum, pi and e."),
            ("round(2.345, 2) mod 1", "round(2.345, 2) mod 1 = 0.35"),
            ("-0", "-0 = 0"),
            ("1/7*7", "1/7*7 = 1"),
            ("2**10", "2**10 = 1024"),
            ("tau/0.5", "tau/0.5 = about 12.5663706143592"),
            ("1.005e2", "1.005e2 = 100.5"),
            ("sqrt(2)^2", "sqrt(2)^2 = about 2"),
            ("1e-7", "1e-7 = 0.0000001"),
            ("0.1^30", "0.1^30 = 0.000000000000000000000000000001"),
        ];
        for (sum, want) in node {
            assert_eq!(calc(sum), want);
        }
        assert_eq!(run(&json!({ "sum": 12 }), true).unwrap(), "12 = 12 (worked out by the calculator; give this number as it is).");
        assert_eq!(run(&json!({ "sum": 0 }), true).unwrap_err(), "There was no sum to work out.");
        assert_eq!(run(&json!({ "value": "3", "from": "constructor", "to": "constructor" }), true).unwrap(), "3 constructor = 3 constructor (worked out by the calculator; give this number as it is).");
    }

    #[test]
    fn units_and_the_routine_s_own_field() {
        let r = run(&json!({ "value": "5", "from": "km", "to": "miles" }), true).unwrap();
        assert_eq!(r, "5 km = 3.10685596119 miles (worked out by the calculator; give this number as it is).");
        let r = run(&json!({ "value": 100, "from": "degrees F", "to": "C" }), true).unwrap();
        assert_eq!(r, "100 degrees F = 37.7777777778 C (worked out by the calculator; give this number as it is).");
        assert_eq!(run(&json!({ "from": "kg", "to": "lb" }), true).unwrap(), "1 kg = 2.20462262185 lb (worked out by the calculator; give this number as it is).");
        assert_eq!(run(&json!({ "value": "1", "from": "km", "to": "kg" }), true).unwrap_err(), "I can't turn km (length) into kg (mass).");
        assert_eq!(run(&json!({ "value": "1", "from": "C", "to": "km" }), true).unwrap_err(), "I can't turn C into km: only one of them is a temperature.");
        assert_eq!(run(&json!({ "value": "1", "from": "parsec", "to": "km" }), true).unwrap_err(), "I don't know the unit \"parsec\". I know length, mass, volume, area, speed, time, data, energy, pressure, power, temperature units, like km, lb, cup, mph, GB, kWh.");
        // A routine sends the table's field, expression, which the tool doesn't read (Node's quirk).
        assert_eq!(run(&json!({ "expression": "1+1" }), true).unwrap_err(), "There was no sum to work out.");
        assert_eq!(run(&json!({ "sum": "1" }), false).unwrap(), OFF);
        assert_eq!(summary(&json!({ "sum": "1+1" })), "calculate: 1+1");
        assert_eq!(summary(&json!({ "value": "5", "from": "km", "to": "mi" })), "convert: 5 km to mi");
    }

    #[test]
    fn numbers_are_written_as_javascript_writes_them() {
        assert_eq!(js_number(1e21), "1e+21");
        assert_eq!(js_number(1e-7), "1e-7");
        assert_eq!(js_number(123.456), "123.456");
        assert_eq!(js_number(0.000001), "0.000001");
        assert_eq!(js_exponential(1.5e-7), "1.5e-7");
        assert_eq!(round_sig(100000000000000.5, 15), 100000000000001.0);
        assert_eq!(round_sig(-2.675, 3), -2.67);
        assert_eq!(round_sig(1e15 - 0.125, 15), 1e15);
    }
}

#[cfg(test)]
mod date_tests {
    use super::*;
    use serde_json::json;

    fn calc(s: &str) -> String {
        match run(&json!({ "sum": s }), true) {
            Ok(t) => t.trim_end_matches(" (worked out by the calculator; give this as it is).").to_string(),
            Err(e) => format!("Error: {e}"),
        }
    }

    /// Models issue 189: the ways a model writes a date sum, and a date never read as a subtraction.
    #[test]
    fn dates_add_days_and_count_the_days_between() {
        assert_eq!(calc("2026-11-07 - 5"), "2026-11-07 - 5 = 2026-11-02 (Monday)");
        assert_eq!(calc("2027-01-27 - 2026-01-27"), "2027-01-27 - 2026-01-27 = 365 days");
        assert_eq!(calc("date(\"2027-04-03\") - 104 days"), "date(\"2027-04-03\") - 104 days = 2026-12-20 (Sunday)");
        assert_eq!(calc("2026-12-08 + 21 days"), "2026-12-08 + 21 days = 2026-12-29 (Tuesday)");
        assert_eq!(calc("(date(2026,9,7) - date(2026,7,31))"), "(date(2026,9,7) - date(2026,7,31)) = 38 days");
        assert_eq!(calc("(date(2027,1,27) - date(2026,1,27)).days"), "(date(2027,1,27) - date(2026,1,27)).days = 365 days");
        assert_eq!(calc("date(2026-11-02) + 45 days"), "date(2026-11-02) + 45 days = 2026-12-17 (Thursday)");
        assert_eq!(calc("2026-12-08 - 2 weeks"), "2026-12-08 - 2 weeks = 2026-11-24 (Tuesday)");
        assert_eq!(calc("(2026-12-08) + (3 + 4) days"), "(2026-12-08) + (3 + 4) days = 2026-12-15 (Tuesday)");
        assert_eq!(calc("2024-02-28 + 1"), "2024-02-28 + 1 = 2024-02-29 (Thursday)");
        assert_eq!(calc("2026-12-08 - 2026-12-09"), "2026-12-08 - 2026-12-09 = -1 day");
        assert!(calc("2026-02-30 + 1").starts_with("Error: 2026-02-30 isn't a real date."));
        assert!(calc("2026-12-08 + 2026-12-09").starts_with("Error: I read the dates in that sum, but not how they go together."));
        assert!(calc("2026-12-08 * 2").starts_with("Error: I read the dates"));
        assert!(calc("2026-12-08 + 1.5").starts_with("Error: Days must be whole numbers."));
        assert_eq!(calc("[21+273-60-10, 159-14-10]"), "Error: Give one sum at a time.");
        // Not dates: plain sums are as before.
        assert_eq!(run(&json!({ "sum": "2026 - 11 - 7" }), true).unwrap(), "2026 - 11 - 7 = 2008 (worked out by the calculator; give this number as it is).");
    }
}
