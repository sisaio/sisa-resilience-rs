//! The retry strategy's parts: the wait between attempts and the budget that caps retries.

use std::{
    hash::{BuildHasher, RandomState},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use crate::settings::{Jitter, RetrySettings};

/// Decimal settings such as 0.0004 should buy a retry in exactly 2,500 calls.
/// This scale keeps each deposit within the integer precision of an f64.
const UNITS_PER_RETRY: u64 = 1_000_000_000_000_000;

/// The most retries a budget saves up: enough for a burst after a quiet spell, few enough that a
/// long quiet spell can't pay for a retry storm.
const MAX_RETRIES_SAVED: u64 = 10;

/// A random fraction in `[0, 1)`. Each `RandomState` is seeded differently, so hashing nothing
/// with a new one gives a fresh random `u64` without a dependency; jitter needs no more.
fn random_fraction() -> f64 {
    let bits = RandomState::new().hash_one(()) >> 11;
    // 53 random bits, the precision of an `f64`, scaled into `[0, 1)`.
    bits as f64 / (1_u64 << 53) as f64
}

/// The wait after attempt `number` failed: `base_delay_ms` doubled for each attempt before it, at
/// most `max_delay_ms`, spread by the jitter, and never under what the dependency asked for.
pub(crate) fn delay(
    settings: &RetrySettings,
    number: u32,
    retry_after: Option<Duration>,
) -> Duration {
    let doubling = 2_u32.saturating_pow(number.saturating_sub(1));
    let backoff = settings
        .base_delay()
        .saturating_mul(doubling)
        .min(settings.max_delay());
    let spread = match settings.jitter {
        Jitter::Full => backoff.mul_f64(random_fraction()),
        Jitter::None => backoff,
    };

    spread.max(retry_after.unwrap_or_default())
}

/// The retries a pipeline may still make, shared by its clones: each call adds `budget_ratio` of
/// a retry, and each retry takes a whole one.
#[derive(Debug)]
pub(crate) struct RetryBudget {
    units: AtomicU64,
    per_call: u64,
}

impl RetryBudget {
    /// A full budget that each call refills by `ratio` of a retry.
    pub(crate) fn new(ratio: f64) -> Self {
        let scale = UNITS_PER_RETRY as f64;
        let mut per_call = (ratio * scale).round() as u64;
        // Compare in the original units so rounding cannot grant more than requested.
        if per_call as f64 / scale > ratio {
            per_call -= 1;
        }
        Self {
            units: AtomicU64::new(MAX_RETRIES_SAVED * UNITS_PER_RETRY),
            per_call,
        }
    }

    /// Sets the budget to what `change` makes of it, unless `change` returns `None`; returns
    /// whether it did. Retries `change` when another call changed the budget meanwhile.
    fn update(&self, change: impl Fn(u64) -> Option<u64>) -> bool {
        let mut current = self.units.load(Ordering::Relaxed);
        while let Some(next) = change(current) {
            match self.units.compare_exchange_weak(
                current,
                next,
                Ordering::Relaxed,
                Ordering::Relaxed,
            ) {
                Ok(_) => return true,
                Err(actual) => current = actual,
            }
        }
        false
    }

    /// Adds one call's share, up to the most the budget saves.
    pub(crate) fn deposit(&self) {
        self.credit(self.per_call);
    }

    fn credit(&self, amount: u64) {
        let most = MAX_RETRIES_SAVED * UNITS_PER_RETRY;
        self.update(|units| (units < most).then(|| (units + amount).min(most)));
    }

    /// Takes one retry from the budget; `false`, taking nothing, when it holds less than one.
    fn withdraw(&self) -> bool {
        self.update(|units| units.checked_sub(UNITS_PER_RETRY))
    }

    /// Hold a retry while waiting. Dropping the call refunds it until the operation starts.
    pub(crate) fn reserve(&self) -> Option<Reservation<'_>> {
        self.withdraw().then(|| Reservation { budget: Some(self) })
    }
}

pub(crate) struct Reservation<'a> {
    budget: Option<&'a RetryBudget>,
}

impl Reservation<'_> {
    pub(crate) fn spend(mut self) {
        self.budget = None;
    }
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        if let Some(budget) = self.budget {
            budget.credit(UNITS_PER_RETRY);
        }
    }
}

/// A classifier may ask for a wait too large for one timer when the total timeout is off.
pub(crate) async fn sleep(mut wait: Duration) {
    let chunk = Duration::from_millis(crate::settings::MAX_DURATION_MS);
    while wait > chunk {
        tokio::time::sleep(chunk).await;
        wait -= chunk;
    }
    tokio::time::sleep(wait).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exact(base_delay_ms: u64, max_delay_ms: u64) -> RetrySettings {
        RetrySettings {
            base_delay_ms,
            max_delay_ms,
            jitter: Jitter::None,
            ..RetrySettings::default()
        }
    }

    #[test]
    fn the_delay_doubles_after_each_attempt() {
        let settings = exact(100, 5_000);

        let delays: Vec<_> = (1..=4)
            .map(|number| delay(&settings, number, None))
            .collect();

        assert_eq!(delays, [100, 200, 400, 800].map(Duration::from_millis));
    }

    #[test]
    fn the_delay_stops_at_the_max_delay() {
        let settings = exact(100, 5_000);

        assert_eq!(delay(&settings, 40, None), Duration::from_secs(5));
    }

    #[test]
    fn full_jitter_waits_at_most_the_backoff() {
        let settings = RetrySettings::default();

        for _ in 0..100 {
            assert!(delay(&settings, 3, None) <= Duration::from_millis(400));
        }
    }

    #[test]
    fn full_jitter_spreads_the_waits() {
        let settings = RetrySettings::default();

        let first = delay(&settings, 3, None);

        assert!((0..100).any(|_| delay(&settings, 3, None) != first));
    }

    #[test]
    fn the_delay_is_at_least_the_wait_the_dependency_asked_for() {
        let settings = exact(100, 5_000);

        let wait = delay(&settings, 1, Some(Duration::from_secs(30)));

        assert_eq!(wait, Duration::from_secs(30));
    }

    #[test]
    fn a_new_budget_pays_for_ten_retries() {
        let budget = RetryBudget::new(0.1);

        let paid = (0..20).filter(|_| budget.withdraw()).count();

        assert_eq!(paid, 10);
    }

    #[test]
    fn ten_calls_at_a_tenth_pay_for_one_retry() {
        let budget = RetryBudget::new(0.1);
        while budget.withdraw() {}

        (0..10).for_each(|_| budget.deposit());

        assert!(budget.withdraw());
        assert!(!budget.withdraw());
    }

    #[test]
    fn the_budget_saves_at_most_ten_retries() {
        let budget = RetryBudget::new(0.5);

        (0..100).for_each(|_| budget.deposit());

        assert_eq!((0..20).filter(|_| budget.withdraw()).count(), 10);
    }

    #[test]
    fn small_deposits_neither_round_up_nor_disappear() {
        for (ratio, calls) in [(0.0006, 1667), (0.0004, 2500)] {
            let budget = RetryBudget::new(ratio);
            while budget.withdraw() {}
            for _ in 1..calls {
                budget.deposit();
            }
            assert!(!budget.withdraw());
            budget.deposit();
            assert!(budget.withdraw());
        }
    }

    #[test]
    fn refunding_a_reservation_cannot_overfill_the_budget() {
        let budget = RetryBudget::new(0.5);
        let reserved = budget.reserve().unwrap();
        budget.deposit();
        budget.deposit();
        drop(reserved);
        assert_eq!((0..11).filter(|_| budget.withdraw()).count(), 10);
    }
}
