// Whole numbers of any size, as JavaScript's BigInt does them, for the calculator (calc.rs): add, take away, times,
// divide (truncating toward zero, as BigInt's / does), powers, and the decimal text both ways. Small and plain: the
// calculator keeps its numbers under 400 digits, so schoolbook sums are quick enough.

use std::cmp::Ordering;

/// A signed whole number: the size in base 2^32 limbs, lowest first, with no high zero limbs; zero is never negative.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Big {
    neg: bool,
    mag: Vec<u32>,
}

fn trim(v: &mut Vec<u32>) {
    while v.last() == Some(&0) {
        v.pop();
    }
}

fn cmp_mag(a: &[u32], b: &[u32]) -> Ordering {
    if a.len() != b.len() {
        return a.len().cmp(&b.len());
    }
    for i in (0..a.len()).rev() {
        if a[i] != b[i] {
            return a[i].cmp(&b[i]);
        }
    }
    Ordering::Equal
}

fn add_mag(a: &[u32], b: &[u32]) -> Vec<u32> {
    let (a, b) = if a.len() >= b.len() { (a, b) } else { (b, a) };
    let mut out = Vec::with_capacity(a.len() + 1);
    let mut carry = 0u64;
    for (i, &x) in a.iter().enumerate() {
        let s = x as u64 + *b.get(i).unwrap_or(&0) as u64 + carry;
        out.push(s as u32);
        carry = s >> 32;
    }
    if carry > 0 {
        out.push(carry as u32);
    }
    out
}

/// a - b, with a >= b.
fn sub_mag(a: &[u32], b: &[u32]) -> Vec<u32> {
    let mut out = Vec::with_capacity(a.len());
    let mut borrow = 0i64;
    for (i, &x) in a.iter().enumerate() {
        let mut d = x as i64 - *b.get(i).unwrap_or(&0) as i64 - borrow;
        borrow = 0;
        if d < 0 {
            d += 1 << 32;
            borrow = 1;
        }
        out.push(d as u32);
    }
    trim(&mut out);
    out
}

fn mul_mag(a: &[u32], b: &[u32]) -> Vec<u32> {
    if a.is_empty() || b.is_empty() {
        return vec![];
    }
    let mut out = vec![0u32; a.len() + b.len()];
    for (i, &x) in a.iter().enumerate() {
        let mut carry = 0u64;
        for (j, &y) in b.iter().enumerate() {
            let t = x as u64 * y as u64 + out[i + j] as u64 + carry;
            out[i + j] = t as u32;
            carry = t >> 32;
        }
        let mut k = i + b.len();
        while carry > 0 {
            let t = out[k] as u64 + carry;
            out[k] = t as u32;
            carry = t >> 32;
            k += 1;
        }
    }
    trim(&mut out);
    out
}

/// (quotient, remainder) of a small divisor.
fn divmod_small(a: &[u32], d: u32) -> (Vec<u32>, u32) {
    let mut q = vec![0u32; a.len()];
    let mut r = 0u64;
    for i in (0..a.len()).rev() {
        let cur = (r << 32) | a[i] as u64;
        q[i] = (cur / d as u64) as u32;
        r = cur % d as u64;
    }
    trim(&mut q);
    (q, r as u32)
}

fn bits(a: &[u32]) -> usize {
    match a.last() {
        None => 0,
        Some(&top) => (a.len() - 1) * 32 + (32 - top.leading_zeros() as usize),
    }
}

fn bit(a: &[u32], i: usize) -> bool {
    a.get(i / 32).is_some_and(|w| (w >> (i % 32)) & 1 == 1)
}

fn shl1_or(r: &mut Vec<u32>, b: bool) {
    let mut carry = b as u32;
    for w in r.iter_mut() {
        let next = *w >> 31;
        *w = (*w << 1) | carry;
        carry = next;
    }
    if carry > 0 {
        r.push(carry);
    }
}

/// (quotient, remainder) of magnitudes; d is not zero.
fn divmod_mag(a: &[u32], d: &[u32]) -> (Vec<u32>, Vec<u32>) {
    if cmp_mag(a, d) == Ordering::Less {
        return (vec![], a.to_vec());
    }
    if d.len() == 1 {
        let (q, r) = divmod_small(a, d[0]);
        return (q, if r == 0 { vec![] } else { vec![r] });
    }
    let n = bits(a);
    let mut q = vec![0u32; a.len()];
    let mut r: Vec<u32> = vec![];
    for i in (0..n).rev() {
        shl1_or(&mut r, bit(a, i));
        if cmp_mag(&r, d) != Ordering::Less {
            r = sub_mag(&r, d);
            q[i / 32] |= 1 << (i % 32);
        }
    }
    trim(&mut q);
    (q, r)
}

impl Big {
    pub fn zero() -> Big {
        Big { neg: false, mag: vec![] }
    }
    pub fn from_i64(v: i64) -> Big {
        let u = v.unsigned_abs();
        let mut mag = vec![u as u32, (u >> 32) as u32];
        trim(&mut mag);
        Big { neg: v < 0 && u != 0, mag }
    }
    fn of(neg: bool, mut mag: Vec<u32>) -> Big {
        trim(&mut mag);
        let neg = neg && !mag.is_empty();
        Big { neg, mag }
    }
    /// BigInt("digits"): plain decimal digits (an empty text is 0).
    pub fn parse(digits: &str) -> Big {
        let mut mag: Vec<u32> = vec![];
        for chunk in digits.as_bytes().chunks(9) {
            let mut mul = 1u64;
            let mut add = 0u64;
            for &c in chunk {
                mul *= 10;
                add = add * 10 + (c - b'0') as u64;
            }
            let mut carry = add;
            for w in mag.iter_mut() {
                let t = *w as u64 * mul + carry;
                *w = t as u32;
                carry = t >> 32;
            }
            if carry > 0 {
                mag.push(carry as u32);
            }
        }
        Big::of(false, mag)
    }
    pub fn is_zero(&self) -> bool {
        self.mag.is_empty()
    }
    pub fn is_neg(&self) -> bool {
        self.neg
    }
    pub fn abs(&self) -> Big {
        Big { neg: false, mag: self.mag.clone() }
    }
    pub fn neg(&self) -> Big {
        Big::of(!self.neg, self.mag.clone())
    }
    pub fn add(&self, o: &Big) -> Big {
        if self.neg == o.neg {
            return Big::of(self.neg, add_mag(&self.mag, &o.mag));
        }
        match cmp_mag(&self.mag, &o.mag) {
            Ordering::Less => Big::of(o.neg, sub_mag(&o.mag, &self.mag)),
            _ => Big::of(self.neg, sub_mag(&self.mag, &o.mag)),
        }
    }
    pub fn sub(&self, o: &Big) -> Big {
        self.add(&o.neg())
    }
    pub fn mul(&self, o: &Big) -> Big {
        Big::of(self.neg != o.neg, mul_mag(&self.mag, &o.mag))
    }
    /// BigInt's a / b: truncated toward zero. b is not zero.
    pub fn div(&self, o: &Big) -> Big {
        Big::of(self.neg != o.neg, divmod_mag(&self.mag, &o.mag).0)
    }
    /// BigInt's a % b: the sign of a. b is not zero.
    pub fn rem(&self, o: &Big) -> Big {
        Big::of(self.neg, divmod_mag(&self.mag, &o.mag).1)
    }
    pub fn pow(&self, mut e: u64) -> Big {
        let mut out = Big::from_i64(1);
        let mut b = self.clone();
        while e > 0 {
            if e & 1 == 1 {
                out = out.mul(&b);
            }
            e >>= 1;
            if e > 0 {
                b = b.mul(&b);
            }
        }
        out
    }
    pub fn compare(&self, o: &Big) -> Ordering {
        match (self.neg, o.neg) {
            (false, true) => Ordering::Greater,
            (true, false) => Ordering::Less,
            (false, false) => cmp_mag(&self.mag, &o.mag),
            (true, true) => cmp_mag(&o.mag, &self.mag),
        }
    }
    /// The number as an i64 when it fits.
    pub fn to_i64(&self) -> Option<i64> {
        if self.mag.len() > 2 {
            return None;
        }
        let u = self.mag.first().copied().unwrap_or(0) as u64 | (self.mag.get(1).copied().unwrap_or(0) as u64) << 32;
        if self.neg {
            (u <= 1 << 63).then(|| (u as i128).wrapping_neg() as i64)
        } else {
            i64::try_from(u).ok()
        }
    }
    /// Number(big): the nearest double (Infinity past the largest).
    pub fn to_f64(&self) -> f64 {
        self.to_string().parse::<f64>().unwrap_or(f64::NAN)
    }
}

impl std::fmt::Display for Big {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.mag.is_empty() {
            return f.write_str("0");
        }
        let mut parts = vec![];
        let mut cur = self.mag.clone();
        while !cur.is_empty() {
            let (q, r) = divmod_small(&cur, 1_000_000_000);
            parts.push(r);
            cur = q;
        }
        let mut s = String::new();
        if self.neg {
            s.push('-');
        }
        s.push_str(&parts.last().unwrap().to_string());
        for p in parts.iter().rev().skip(1) {
            s.push_str(&format!("{p:09}"));
        }
        f.write_str(&s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_as_bigint_does_them() {
        let a = Big::parse("123456789012345678901234567890");
        let b = Big::parse("987654321098765432109876543210");
        assert_eq!(a.add(&b).to_string(), "1111111110111111111011111111100");
        assert_eq!(a.sub(&b).to_string(), "-864197532086419753208641975320");
        assert_eq!(a.mul(&b).to_string(), "121932631137021795226185032733622923332237463801111263526900");
        assert_eq!(b.div(&a).to_string(), "8");
        assert_eq!(b.rem(&a).to_string(), "9000000000900000000090");
        assert_eq!(Big::from_i64(-7).div(&Big::from_i64(2)).to_string(), "-3");
        assert_eq!(Big::from_i64(-7).rem(&Big::from_i64(2)).to_string(), "-1");
        assert_eq!(Big::from_i64(2).pow(100).to_string(), "1267650600228229401496703205376");
        assert_eq!(Big::parse("0012").to_string(), "12");
        assert_eq!(Big::parse("").to_string(), "0");
        assert_eq!(Big::from_i64(i64::MIN).to_i64(), Some(i64::MIN));
        assert_eq!(Big::parse("9007199254740993").to_f64(), 9007199254740992.0);
        assert_eq!(Big::from_i64(10).pow(400).to_f64(), f64::INFINITY);
    }
}
