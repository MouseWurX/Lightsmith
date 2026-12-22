//! Numbers and units as words, so a voice reads "Hull twenty nine percent" the same way every time instead of
//! guessing at "29%" or "1,250 m/s".

const ONES: [&str; 20] = [
    "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve",
    "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen", "nineteen",
];
const TENS: [&str; 10] = ["", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];
const SCALES: [(u64, &str); 4] = [(1_000_000_000_000, "trillion"), (1_000_000_000, "billion"), (1_000_000, "million"), (1_000, "thousand")];

/// A whole number in words: 30 -> "thirty", 1250 -> "one thousand two hundred fifty", -5 -> "minus five".
pub fn int(n: i64) -> String {
    if n < 0 {
        return format!("minus {}", words(n.unsigned_abs()));
    }
    words(n as u64)
}

fn words(n: u64) -> String {
    if n == 0 {
        return ONES[0].to_string();
    }
    let mut out: Vec<String> = Vec::new();
    let mut rest = n;
    for (size, name) in SCALES {
        if rest >= size {
            out.push(format!("{} {name}", under_thousand(rest / size)));
            rest %= size;
        }
    }
    if rest > 0 {
        out.push(under_thousand(rest));
    }
    out.join(" ")
}

/// 1 to 999 (a group of a larger number can be above 999 only for the trillions, which nobody reads aloud).
fn under_thousand(n: u64) -> String {
    if n >= 1000 {
        return words(n);
    }
    let mut out: Vec<&str> = Vec::new();
    let (h, r) = (n / 100, n % 100);
    if h > 0 {
        out.push(ONES[h as usize]);
        out.push("hundred");
    }
    if r >= 20 {
        out.push(TENS[(r / 10) as usize]);
        if r % 10 > 0 {
            out.push(ONES[(r % 10) as usize]);
        }
    } else if r > 0 {
        out.push(ONES[r as usize]);
    }
    out.join(" ")
}

/// Any number, to at most one decimal: 12.5 -> "twelve point five", 12.04 -> "twelve", -0.5 -> "minus zero point five".
pub fn number(v: f64) -> String {
    if !v.is_finite() {
        return "unknown".to_string();
    }
    let tenths = (v * 10.0).round() as i64;
    let (whole, frac) = (tenths / 10, (tenths % 10).abs());
    if frac == 0 {
        return int(whole);
    }
    let sign = if tenths < 0 && whole == 0 { "minus " } else { "" };
    format!("{sign}{} point {}", int(whole), ONES[frac as usize])
}

/// A unit in words, singular for exactly one: ("m/s", 1) -> "meter per second", ("%", 30) -> "percent".
/// A unit it doesn't know is read as written.
pub fn unit(u: &str, value: i64) -> String {
    let one = value.abs() == 1;
    let (singular, plural) = match u.trim() {
        "%" | "percent" | "pct" => ("percent", "percent"),
        "m/s" | "mps" => ("meter per second", "meters per second"),
        "m" => ("meter", "meters"),
        "km" => ("kilometer", "kilometers"),
        "C" | "°C" | "deg" | "degrees" => ("degree", "degrees"),
        "s" | "sec" => ("second", "seconds"),
        other => return other.to_string(),
    };
    (if one { singular } else { plural }).to_string()
}

/// A rounded whole number with its unit: (250.4, "m/s") -> "two hundred fifty meters per second".
pub fn quantity(v: f64, u: &str) -> String {
    if !v.is_finite() {
        return "unknown".to_string();
    }
    let n = v.round() as i64;
    let u = unit(u, n);
    if u.is_empty() { int(n) } else { format!("{} {u}", int(n)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_numbers_read_as_words() {
        assert_eq!(int(0), "zero");
        assert_eq!(int(7), "seven");
        assert_eq!(int(13), "thirteen");
        assert_eq!(int(30), "thirty");
        assert_eq!(int(42), "forty two");
        assert_eq!(int(100), "one hundred");
        assert_eq!(int(101), "one hundred one");
        assert_eq!(int(999), "nine hundred ninety nine");
        assert_eq!(int(1000), "one thousand");
        assert_eq!(int(1250), "one thousand two hundred fifty");
        assert_eq!(int(20_015), "twenty thousand fifteen");
        assert_eq!(int(1_000_001), "one million one");
        assert_eq!(int(2_500_000_000), "two billion five hundred million");
        assert_eq!(int(-5), "minus five");
        assert_eq!(int(i64::MIN).split(' ').next(), Some("minus"), "the smallest number doesn't overflow");
    }

    #[test]
    fn decimals_read_to_one_place() {
        assert_eq!(number(12.5), "twelve point five");
        assert_eq!(number(12.04), "twelve");
        assert_eq!(number(29.96), "thirty");
        assert_eq!(number(-0.5), "minus zero point five");
        assert_eq!(number(-3.2), "minus three point two");
        assert_eq!(number(f64::NAN), "unknown");
    }

    #[test]
    fn units_read_as_words_and_agree_with_the_number() {
        assert_eq!(quantity(30.0, "%"), "thirty percent");
        assert_eq!(quantity(250.4, "m/s"), "two hundred fifty meters per second");
        assert_eq!(quantity(1.0, "m/s"), "one meter per second");
        assert_eq!(quantity(-1.0, "C"), "minus one degree");
        assert_eq!(quantity(1250.0, "m"), "one thousand two hundred fifty meters");
        assert_eq!(quantity(3.0, "SCU"), "three SCU");
        assert_eq!(quantity(3.0, ""), "three");
    }
}
