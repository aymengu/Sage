//! Short, readable counts for the stats overlay (no GPU needed).

/// Names of the powers of 1000, starting at 10^3.
const NAMES: [&str; 11] = [
    "thousand", "million", "billion", "trillion", "quadrillion", "quintillion", "sextillion", "septillion", "octillion", "nonillion", "decillion",
];

/// `1.2e36` style, for numbers beyond the names.
fn sci(n: f64) -> String {
    format!("{n:.1e}").replace(".0e", "e")
}

/// A count written short: `384`, `1.5 million`, `1 trillion`, `2 sextillion`. At most one decimal, no
/// trailing `.0`; past decillion it falls back to `1.2e36`. Negative and non-finite values read `0`.
pub fn short_count(n: f64) -> String {
    if !n.is_finite() || n < 0.5 {
        return "0".into();
    }
    if n < 1000.0 {
        return format!("{}", n.round() as u64);
    }
    let mut idx = 0usize; // index into NAMES
    let mut v = n / 1000.0;
    while v >= 1000.0 && idx + 1 < NAMES.len() {
        v /= 1000.0;
        idx += 1;
    }
    if v >= 1000.0 {
        return sci(n);
    }
    // Round to one decimal first: 999.96 million is "1 billion", not "1000 million".
    let mut r = (v * 10.0).round() / 10.0;
    if r >= 1000.0 {
        if idx + 1 < NAMES.len() {
            r /= 1000.0;
            idx += 1;
        } else {
            return sci(n);
        }
    }
    let num = if r.fract() == 0.0 { format!("{}", r as u64) } else { format!("{r:.1}") };
    format!("{num} {}", NAMES[idx])
}

#[cfg(test)]
mod tests {
    use super::short_count;

    #[test]
    fn small_numbers_stay_plain() {
        assert_eq!(short_count(0.0), "0");
        assert_eq!(short_count(6.0), "6");
        assert_eq!(short_count(384.0), "384");
        assert_eq!(short_count(999.0), "999");
    }

    #[test]
    fn big_numbers_use_words() {
        assert_eq!(short_count(1_000.0), "1 thousand");
        assert_eq!(short_count(1_500_000.0), "1.5 million");
        assert_eq!(short_count(1e9), "1 billion");
        assert_eq!(short_count(1e12), "1 trillion");
        assert_eq!(short_count(2.5e15), "2.5 quadrillion");
        assert_eq!(short_count(1e21), "1 sextillion");
        assert_eq!(short_count(7.3e33), "7.3 decillion");
    }

    #[test]
    fn rounding_rolls_over_to_the_next_name() {
        assert_eq!(short_count(999_960_000.0), "1 billion");
        assert_eq!(short_count(999_940_000.0), "999.9 million");
        assert_eq!(short_count(999_999.0), "1 million");
    }

    #[test]
    fn huge_and_odd_values_do_not_panic() {
        assert_eq!(short_count(f64::NAN), "0");
        assert_eq!(short_count(-5.0), "0");
        assert_eq!(short_count(f64::INFINITY), "0");
        assert!(short_count(1.2e40).contains('e'));
    }
}
