//! Python-flavoured numbers: values stay integral until a float is mixed in,
//! and are printed exactly like CPython's `repr()` / `'%g'` would.

use std::cmp::Ordering;
use std::fmt;
use std::ops::{Add, AddAssign, Sub, SubAssign};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Num {
    Int(i64),
    Float(f64),
}

impl Default for Num {
    fn default() -> Self {
        Num::Int(0)
    }
}

impl Num {
    pub fn as_f64(self) -> f64 {
        match self {
            Num::Int(i) => i as f64,
            Num::Float(f) => f,
        }
    }

    pub fn total_cmp(self, other: Num) -> Ordering {
        match (self, other) {
            (Num::Int(a), Num::Int(b)) => a.cmp(&b),
            _ => self.as_f64().partial_cmp(&other.as_f64()).unwrap_or(Ordering::Equal),
        }
    }
}

impl Add for Num {
    type Output = Num;
    fn add(self, rhs: Num) -> Num {
        match (self, rhs) {
            (Num::Int(a), Num::Int(b)) => Num::Int(a + b),
            _ => Num::Float(self.as_f64() + rhs.as_f64()),
        }
    }
}

impl Sub for Num {
    type Output = Num;
    fn sub(self, rhs: Num) -> Num {
        match (self, rhs) {
            (Num::Int(a), Num::Int(b)) => Num::Int(a - b),
            _ => Num::Float(self.as_f64() - rhs.as_f64()),
        }
    }
}

impl AddAssign for Num {
    fn add_assign(&mut self, rhs: Num) {
        *self = *self + rhs;
    }
}

impl SubAssign for Num {
    fn sub_assign(&mut self, rhs: Num) {
        *self = *self - rhs;
    }
}

/// Python's `str()`
impl fmt::Display for Num {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Num::Int(i) => write!(f, "{i}"),
            Num::Float(x) => f.write_str(&py_repr(*x)),
        }
    }
}

/// Split Rust's `{:e}` output into (sign, digits without the point, exponent)
fn sci_parts(s: &str) -> (&'static str, String, i32) {
    let (mant, exp) = s.split_once('e').expect("exponent");
    let (sign, mant) = match mant.strip_prefix('-') {
        Some(m) => ("-", m),
        None => ("", mant),
    };
    (sign, mant.replace('.', ""), exp.parse().expect("exponent"))
}

/// CPython's `repr(float)`: shortest round-trip digits, fixed notation for `1e-4 <= |x| < 1e16`
pub fn py_repr(x: f64) -> String {
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf" } else { "-inf" }.into();
    }
    let (sign, digits, exp) = sci_parts(&format!("{x:e}"));
    if (-4..16).contains(&exp) {
        let body = if exp >= 0 {
            let int_len = exp as usize + 1;
            if digits.len() <= int_len {
                format!("{digits}{}.0", "0".repeat(int_len - digits.len()))
            } else {
                format!("{}.{}", &digits[..int_len], &digits[int_len..])
            }
        } else {
            format!("0.{}{digits}", "0".repeat((-exp - 1) as usize))
        };
        format!("{sign}{body}")
    } else {
        let frac = if digits.len() > 1 { format!(".{}", &digits[1..]) } else { String::new() };
        let esign = if exp < 0 { '-' } else { '+' };
        format!("{sign}{}{frac}e{esign}{:02}", &digits[..1], exp.abs())
    }
}

fn strip_fraction_zeros(s: &str) -> &str {
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.') } else { s }
}

/// CPython's `'%g' % x` (6 significant digits)
pub fn py_g(x: f64) -> String {
    const PREC: i32 = 6;
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf" } else { "-inf" }.into();
    }
    if x == 0.0 {
        return if x.is_sign_negative() { "-0" } else { "0" }.into();
    }
    let sci = format!("{:.*e}", (PREC - 1) as usize, x);
    let (mant, exp) = sci.split_once('e').expect("exponent");
    let exp: i32 = exp.parse().expect("exponent");
    if !(-4..PREC).contains(&exp) {
        let esign = if exp < 0 { '-' } else { '+' };
        format!("{}e{esign}{:02}", strip_fraction_zeros(mant), exp.abs())
    } else {
        strip_fraction_zeros(&format!("{:.*}", (PREC - 1 - exp) as usize, x)).to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repr_matches_python() {
        for (x, want) in [
            (0.0, "0.0"),
            (-0.0, "-0.0"),
            (1.0, "1.0"),
            (100.0, "100.0"),
            (87.8, "87.8"),
            (0.1 + 0.2, "0.30000000000000004"),
            (53.0 / 15.0, "3.533333333333333"),
            (1e16, "1e+16"),
            (1.5e16, "1.5e+16"),
            (123456789012345.0, "123456789012345.0"),
            (0.0001, "0.0001"),
            (0.00001, "1e-05"),
            (-2.5e-7, "-2.5e-07"),
        ] {
            assert_eq!(py_repr(x), want, "{x:e}");
        }
    }

    #[test]
    fn g_matches_python() {
        for (x, want) in [
            (0.0, "0"),
            (538.0, "538"),
            (53.0 / 15.0, "3.53333"),
            (1234567.0, "1.23457e+06"),
            (999999.0, "999999"),
            (0.0001, "0.0001"),
            (0.00001234, "1.234e-05"),
            (70.50000000000001, "70.5"),
            (9.0, "9"),
        ] {
            assert_eq!(py_g(x), want);
        }
    }

    #[test]
    fn int_float_promotion() {
        assert_eq!(Num::Int(1) + Num::Int(2), Num::Int(3));
        assert_eq!(Num::Int(1) + Num::Float(0.5), Num::Float(1.5));
        assert_eq!(Num::Int(1).to_string(), "1");
        assert_eq!(Num::Float(1.0).to_string(), "1.0");
    }
}
