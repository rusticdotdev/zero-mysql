use std::hash::{BuildHasher, RandomState};
use std::time::Duration;

use crate::error::Error;

const BASE: Duration = Duration::from_millis(50);
const CAP: Duration = Duration::from_secs(2);

pub(crate) fn full_jitter(attempt: u32) -> Duration {
    let window = BASE.saturating_mul(1 << attempt.min(31)).min(CAP);
    let random = RandomState::new().hash_one(attempt);
    window.mul_f64(random as f64 / u64::MAX as f64)
}

pub(crate) fn is_permanent(error: &Error) -> bool {
    matches!(
        error,
        Error::InvalidOpts(_) | Error::InvalidUsage(_) | Error::Unsupported(_)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_jitter_stays_within_window() {
        for attempt in 0..64 {
            let window = BASE.saturating_mul(1 << attempt.min(31)).min(CAP);
            for _ in 0..100 {
                assert!(full_jitter(attempt) <= window, "attempt {attempt}");
            }
        }
    }

    #[test]
    fn full_jitter_is_capped() {
        for attempt in [6, 31, 32, u32::MAX] {
            assert!(full_jitter(attempt) <= CAP);
        }
    }
}
