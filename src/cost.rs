//! Time-cost estimates.

/// Hours spent, estimated from author timestamps (seconds).
///
/// <https://github.com/kimmobrunfeldt/git-hours/blob/8aaeee237cb9d9028e7a2592a25ad8468b1f45e4/index.js#L114-L143>
pub fn hours(atimes: &[i64]) -> f64 {
    const MAX_COMMIT_DIFF: i64 = 120 * 60;
    const FIRST_COMMIT_ADDITION_MINUTES: f64 = 120.0;
    let mut dates = atimes.to_vec();
    dates.sort_unstable();
    let res: i64 = dates.windows(2).map(|w| w[1] - w[0]).filter(|&d| d < MAX_COMMIT_DIFF).sum();
    (res as f64 / 60.0 + FIRST_COMMIT_ADDITION_MINUTES) / 60.0
}

/// COCOMO (organic) person-months from lines of code
pub fn cocomo_months(loc: f64) -> f64 {
    3.2 * (loc / 1e3).powf(1.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hours_estimate() {
        assert_eq!(hours(&[]), 2.0);
        // 30 min apart + 120 min initial
        assert_eq!(hours(&[1800, 0]), 2.5);
        // gaps >= 2h are not counted
        assert_eq!(hours(&[0, 7200]), 2.0);
    }
}
