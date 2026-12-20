// Fuzzy name matching for the file index.
//
// Two passes, both on lowercased bytes:
// - In order: the letters of the search appear in the name in order, gaps allowed ("bdgt26" finds "budget_2026.xlsx").
//   A forward pass finds where the letters end, a backward pass finds the tightest start, and that window is scored:
//   points per letter, bonuses at word starts (after / \ _ - . space, a case change, a digit after a letter) and for
//   letters in a row, small costs for gaps. The forward-then-backward window is fzf's first algorithm (junegunn/fzf,
//   MIT); the bonus scheme follows the same idea, with our own numbers.
// - Typos: when a word's letters are not all there in order, the closest stretch of the name within one or two edits
//   (a letter wrong, missing, extra, or two swapped) still matches, with a lower score. Used only when the in-order
//   pass finds too few results, as it costs more.

pub const MATCH: i32 = 16;
const GAP_START: i32 = -3;
const GAP_MORE: i32 = -1;
const BOUNDARY: i32 = 10;
const CAMEL: i32 = 8;
const IN_A_ROW: i32 = 6;
const NAME_START: i32 = 12;
const WHOLE_NAME: i32 = 30;

fn is_sep(b: u8) -> bool {
    matches!(b, b'/' | b'\\' | b'_' | b'-' | b'.' | b' ' | b'(' | b')' | b'[' | b']' | b',' | b'+')
}

/// The bonus for a letter matched at `i`: a word start, a case change or a digit after a letter. `orig` is the name as
/// it is, used for case changes when it lines up byte for byte with `low`.
fn bonus(low: &[u8], orig: &[u8], i: usize) -> i32 {
    if i == 0 {
        return BOUNDARY;
    }
    let prev = low[i - 1];
    if is_sep(prev) {
        return BOUNDARY;
    }
    if orig.len() == low.len() && orig[i - 1].is_ascii_lowercase() && orig[i].is_ascii_uppercase() {
        return CAMEL;
    }
    if low[i].is_ascii_digit() && prev.is_ascii_alphabetic() {
        return CAMEL;
    }
    0
}

/// Scores `pat` (lowercase) against a name (`low` lowercase, `orig` as it is). None when the letters of `pat` are not
/// all in `low`, in order.
pub fn in_order(pat: &[u8], low: &[u8], orig: &[u8]) -> Option<i32> {
    if pat.is_empty() {
        return Some(0);
    }
    if pat.len() > low.len() {
        return None;
    }
    // Forward: where the last letter is first found.
    let mut pi = 0;
    let mut end = usize::MAX;
    for (i, &b) in low.iter().enumerate() {
        if b == pat[pi] {
            pi += 1;
            if pi == pat.len() {
                end = i;
                break;
            }
        }
    }
    if end == usize::MAX {
        return None;
    }
    // Backward from there: the tightest start.
    let mut pi = pat.len() - 1;
    let mut start = end;
    for i in (0..=end).rev() {
        if low[i] == pat[pi] {
            if pi == 0 {
                start = i;
                break;
            }
            pi -= 1;
        }
    }
    // Score the window.
    let mut score = 0;
    let mut pi = 0;
    let mut in_gap = false;
    let mut run = 0;
    let mut run_bonus = 0;
    for i in start..=end {
        if pi < pat.len() && low[i] == pat[pi] {
            let mut b = bonus(low, orig, i);
            if run > 0 {
                // A letter in a row keeps the run's start bonus (a word start matched whole stays strong).
                b = b.max(run_bonus).max(IN_A_ROW);
            } else {
                run_bonus = b;
            }
            if pi == 0 {
                b *= 2;
            }
            score += MATCH + b;
            run += 1;
            in_gap = false;
            pi += 1;
        } else {
            score += if in_gap { GAP_MORE } else { GAP_START };
            in_gap = true;
            run = 0;
        }
    }
    if start == 0 {
        score += NAME_START;
    }
    if pat.len() == low.len() {
        score += WHOLE_NAME;
    }
    Some(score)
}

/// How many typos a word of this length may have: none under 4 letters, one up to 7, two from 8.
pub fn typos_allowed(len: usize) -> usize {
    match len {
        0..=3 => 0,
        4..=7 => 1,
        _ => 2,
    }
}

/// The fewest edits (a letter wrong, missing, extra, or two side by side swapped) that turn `pat` into some stretch of
/// `low`, if it is at most `k`. Sellers' method (any start in the name is free) with the swap of optimal string
/// alignment.
pub fn edits_within(pat: &[u8], low: &[u8], k: usize) -> Option<usize> {
    let m = pat.len();
    if m == 0 || k == 0 || low.len() + k < m {
        return None;
    }
    let n = low.len();
    // Rows over the pattern; columns over the name. Row 0 is all zero: a match may start anywhere.
    let mut prev2 = vec![0usize; n + 1];
    let mut prev = vec![0usize; n + 1];
    let mut cur = vec![0usize; n + 1];
    for i in 1..=m {
        cur[0] = i;
        let mut row_min = cur[0];
        for j in 1..=n {
            let cost = usize::from(pat[i - 1] != low[j - 1]);
            let mut v = (prev[j - 1] + cost).min(prev[j] + 1).min(cur[j - 1] + 1);
            if i > 1 && j > 1 && pat[i - 1] == low[j - 2] && pat[i - 2] == low[j - 1] {
                v = v.min(prev2[j - 2] + 1);
            }
            cur[j] = v;
            row_min = row_min.min(v);
        }
        if row_min > k {
            return None;
        }
        std::mem::swap(&mut prev2, &mut prev);
        std::mem::swap(&mut prev, &mut cur);
    }
    let best = prev.iter().skip(1).copied().min().unwrap_or(usize::MAX);
    (best <= k).then_some(best)
}

/// A typo match's score: well under an in-order match of the same word.
pub fn typo_score(pat_len: usize, edits: usize) -> i32 {
    (pat_len as i32 * MATCH) / 2 - 12 * edits as i32
}

/// Case-insensitive wildcard match of the whole name: `*` any run, `?` one byte. Both lowercase.
pub fn glob(pat: &[u8], low: &[u8]) -> bool {
    let (mut p, mut t) = (0, 0);
    let (mut star, mut mark) = (usize::MAX, 0);
    while t < low.len() {
        if p < pat.len() && (pat[p] == b'?' || pat[p] == low[t]) {
            p += 1;
            t += 1;
        } else if p < pat.len() && pat[p] == b'*' {
            star = p;
            mark = t;
            p += 1;
        } else if star != usize::MAX {
            p = star + 1;
            mark += 1;
            t = mark;
        } else {
            return false;
        }
    }
    while p < pat.len() && pat[p] == b'*' {
        p += 1;
    }
    p == pat.len()
}

/// Whether `pat` occurs in `low` as it is.
pub fn contains(low: &[u8], pat: &[u8]) -> bool {
    pat.is_empty() || low.windows(pat.len()).any(|w| w == pat)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(p: &str, name: &str) -> Option<i32> {
        in_order(p.as_bytes(), name.to_lowercase().as_bytes(), name.as_bytes())
    }

    #[test]
    fn letters_in_order_with_gaps_match() {
        assert!(s("bdgt26", "budget_2026.xlsx").is_some());
        assert!(s("lsmapmd", "lightsmith_MAP.md").is_some());
        assert!(s("xyz", "budget.xlsx").is_none());
        assert!(s("tegdub", "budget").is_none(), "order matters");
    }

    #[test]
    fn word_starts_and_runs_score_higher() {
        // "bud" at the start beats "bud" in the middle of a word.
        assert!(s("bud", "budget.xlsx") > s("bud", "rosebuds.txt"));
        // Letters in a row beat the same letters spread out.
        assert!(s("report", "report.pdf") > s("report", "r_e_p_o_r_t.pdf"));
        // A case change counts as a word start.
        assert!(s("mf", "MyFile.txt") > s("mf", "Myelf.txt"));
        // The whole name matched is best of all.
        assert!(s("notes", "notes") > s("notes", "notes.txt"));
    }

    #[test]
    fn typos_within_one_or_two_edits() {
        assert_eq!(edits_within(b"buget", b"budget_2026.xlsx", 1), Some(1)); // a letter missing
        assert_eq!(edits_within(b"budegt", b"budget.xlsx", 1), Some(1)); // two swapped
        assert_eq!(edits_within(b"budgct", b"budget.xlsx", 1), Some(1)); // a letter wrong
        assert_eq!(edits_within(b"buddget", b"budget.xlsx", 1), Some(1)); // a letter extra
        assert_eq!(edits_within(b"bxdxet", b"budget.xlsx", 1), None);
        assert_eq!(edits_within(b"spreadshet", b"my spreadsheet.ods", 2), Some(1));
        assert_eq!(typos_allowed(3), 0);
        assert_eq!(typos_allowed(5), 1);
        assert_eq!(typos_allowed(9), 2);
        assert!(typo_score(6, 1) < in_order(b"budget", b"budget", b"budget").unwrap());
    }

    #[test]
    fn wildcards_match_the_whole_name() {
        assert!(glob(b"*.blend", b"house.blend"));
        assert!(!glob(b"*.blend", b"house.blend1"));
        assert!(glob(b"img_????.jpg", b"img_0042.jpg"));
        assert!(glob(b"*report*", b"q3 report final.docx"));
        assert!(!glob(b"a*b", b"ac"));
    }
}
