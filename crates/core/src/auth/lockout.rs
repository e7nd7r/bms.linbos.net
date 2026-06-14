//! Per-credential exponential lockout schedule (DES-007 §Lockout).
//!
//! Pure function of the consecutive-failure count — no I/O, so it is unit
//! tested directly. The credential repository applies it: on each failed login
//! it increments the counter and stamps `lockedUntil = now + lockout_after(n)`.

use std::time::Duration;

/// Lockout duration after `consecutive_failures` failed attempts. `None` means
/// no lock yet.
///
/// | failures | lock |
/// |---|---|
/// | 1–4 | none |
/// | 5 | 1 min |
/// | 6 | 5 min |
/// | 7 | 15 min |
/// | 8+ | 1 hour |
pub fn lockout_after(consecutive_failures: u32) -> Option<Duration> {
    match consecutive_failures {
        0..=4 => None,
        5 => Some(Duration::from_secs(60)),
        6 => Some(Duration::from_secs(5 * 60)),
        7 => Some(Duration::from_secs(15 * 60)),
        _ => Some(Duration::from_secs(60 * 60)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_matches_des007() {
        assert_eq!(lockout_after(0), None);
        assert_eq!(lockout_after(4), None);
        assert_eq!(lockout_after(5), Some(Duration::from_secs(60)));
        assert_eq!(lockout_after(6), Some(Duration::from_secs(300)));
        assert_eq!(lockout_after(7), Some(Duration::from_secs(900)));
        assert_eq!(lockout_after(8), Some(Duration::from_secs(3600)));
        assert_eq!(lockout_after(50), Some(Duration::from_secs(3600)));
    }
}
