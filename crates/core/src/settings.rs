//! A pipeline's settings, the settings of each strategy, and the 365-day limit on durations.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;

use crate::SettingsError;

/// The longest any duration setting may be: 365 days, in milliseconds.
pub const MAX_DURATION_MS: u64 = 365 * 24 * 60 * 60 * 1000;

/// Fails when a duration setting is 0, with `if_zero` as the fix, or over [`MAX_DURATION_MS`]. A
/// setting that `None` turns off passes `None` through.
fn check_duration(
    field: &'static str,
    millis: Option<u64>,
    if_zero: &str,
) -> Result<(), SettingsError> {
    match millis {
        Some(0) => Err(SettingsError::new(field, format!("is 0; {if_zero}"))),
        Some(millis) if millis > MAX_DURATION_MS => Err(SettingsError::new(
            field,
            format!("is {millis} ms; the most a pipeline accepts is 365 days"),
        )),
        _ => Ok(()),
    }
}

/// How a retry spreads its wait, so callers that failed together don't retry together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Jitter {
    /// Wait a random time between 0 and the backoff, spreading retries the most.
    Full,
    /// Wait the backoff exactly.
    None,
}

/// How a pipeline retries a call whose attempt failed transiently: up to `max_attempts` attempts,
/// waiting an exponential backoff between them, and no more retries than the retry budget allows.
/// Build them from [`default`](Default::default) and set fields on it, or read them from the
/// `retry` table of a pipeline's settings:
///
/// ```toml
/// [payments-api.retry]
/// max_attempts = 3
/// base_delay_ms = 100
/// max_delay_ms = 5000
/// jitter = "full"
/// budget_ratio = 0.1
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct RetrySettings {
    /// How many attempts a call makes at most, the first included: 3 by default. `1` makes no
    /// retries.
    pub max_attempts: u32,

    /// The wait before the first retry, doubled before each one after: 100 ms by default.
    pub base_delay_ms: u64,

    /// The longest wait between two attempts, whatever the doubling reaches: 5 seconds by default.
    /// A dependency that asks for a longer wait, such as with `Retry-After`, still gets it.
    pub max_delay_ms: u64,

    /// How the wait is spread: [`Jitter::Full`] by default.
    pub jitter: Jitter,

    /// The share of extra load retries may add to the dependency: 0.1 by default, so about one
    /// retry for every ten calls. Each call adds this much to the pipeline's budget and each retry
    /// takes one from it, and a retry the budget can't pay for isn't made. The budget holds at
    /// most 10 retries, which a new pipeline starts with. Deposits round down to 15 decimal
    /// places. Ratios below `1e-15` add nothing after the initial allowance.
    pub budget_ratio: f64,
}

impl RetrySettings {
    /// Fails on the first setting out of range, naming it.
    fn validate(&self) -> Result<(), SettingsError> {
        if self.max_attempts == 0 {
            return Err(SettingsError::new(
                "retry.max_attempts",
                "is 0; use 1 to make no retries",
            ));
        }
        check_duration(
            "retry.base_delay_ms",
            Some(self.base_delay_ms),
            "the first retry needs a wait",
        )?;
        check_duration(
            "retry.max_delay_ms",
            Some(self.max_delay_ms),
            "retries need a wait",
        )?;
        if self.base_delay_ms > self.max_delay_ms {
            return Err(SettingsError::new(
                "retry.base_delay_ms",
                format!(
                    "is {} ms, over `retry.max_delay_ms` ({} ms)",
                    self.base_delay_ms, self.max_delay_ms
                ),
            ));
        }
        if !(self.budget_ratio > 0.0 && self.budget_ratio < 1.0) {
            return Err(SettingsError::new(
                "retry.budget_ratio",
                format!("is {}; it must be over 0 and under 1", self.budget_ratio),
            ));
        }

        Ok(())
    }

    /// The wait before the first retry, as a [`Duration`].
    pub(crate) fn base_delay(&self) -> Duration {
        Duration::from_millis(self.base_delay_ms)
    }

    /// The longest wait between two attempts, as a [`Duration`].
    pub(crate) fn max_delay(&self) -> Duration {
        Duration::from_millis(self.max_delay_ms)
    }
}

// Starting points from the usual guidance: three attempts, 100 ms doubling to at most 5 s with
// full jitter, and at most 10% extra load.
impl Default for RetrySettings {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            base_delay_ms: 100,
            max_delay_ms: 5_000,
            jitter: Jitter::Full,
            budget_ratio: 0.1,
        }
    }
}

/// How a pipeline's circuit breaker decides to stop letting attempts through. It counts the
/// attempts of the last `window_ms`; once it holds `min_attempts` and `failure_ratio` of them
/// failed, it opens and rejects every attempt for `break_ms`, then lets one through as a probe,
/// whose success starts a fresh window. Outstanding attempts from the old window cannot change
/// the new one. Start from [`default`](Default::default) or read the `circuit_breaker` table:
///
/// ```toml
/// [payments-api.circuit_breaker]
/// failure_ratio = 0.5
/// min_attempts = 10
/// window_ms = 30000
/// break_ms = 30000
/// ```
///
/// An attempt fails, for the breaker, when its classifier calls it transient or it runs past the
/// attempt timeout; a success or a permanent failure says the dependency answered.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct CircuitBreakerSettings {
    /// The share of failed attempts in the window that opens the circuit: 0.5 by default.
    pub failure_ratio: f64,

    /// The fewest attempts the window must hold before the circuit can open, so a few failures
    /// on a quiet pipeline don't open it: 10 by default.
    pub min_attempts: u32,

    /// How far back the breaker counts attempts: 30 seconds by default.
    pub window_ms: u64,

    /// How long an open circuit rejects attempts before it lets a probe through: 30 seconds by
    /// default.
    pub break_ms: u64,
}

impl CircuitBreakerSettings {
    /// Fails on the first setting out of range, naming it.
    fn validate(&self) -> Result<(), SettingsError> {
        if !(self.failure_ratio > 0.0 && self.failure_ratio <= 1.0) {
            return Err(SettingsError::new(
                "circuit_breaker.failure_ratio",
                format!("is {}; it must be over 0 and at most 1", self.failure_ratio),
            ));
        }
        if self.min_attempts == 0 {
            return Err(SettingsError::new(
                "circuit_breaker.min_attempts",
                "is 0; use 1 to let a single failure open the circuit",
            ));
        }
        check_duration(
            "circuit_breaker.window_ms",
            Some(self.window_ms),
            "the breaker needs a window to count attempts in",
        )?;
        check_duration(
            "circuit_breaker.break_ms",
            Some(self.break_ms),
            "an open circuit needs a break before its probe",
        )
    }

    /// How far back the breaker counts, as a [`Duration`].
    pub(crate) fn window(&self) -> Duration {
        Duration::from_millis(self.window_ms)
    }

    /// How long an open circuit rejects attempts, as a [`Duration`].
    pub(crate) fn break_duration(&self) -> Duration {
        Duration::from_millis(self.break_ms)
    }
}

// Starting points from the usual guidance: open when half the attempts of the last 30 seconds
// failed, out of at least 10, and probe again after 30 seconds.
impl Default for CircuitBreakerSettings {
    fn default() -> Self {
        Self {
            failure_ratio: 0.5,
            min_attempts: 10,
            window_ms: 30_000,
            break_ms: 30_000,
        }
    }
}

/// How many attempts a pipeline's bulkhead lets run at once, and how many may wait for a turn.
/// An attempt that finds every slot taken and the queue full is rejected at once. Build them from
/// [`default`](Default::default) and set fields on it, or read them from the `bulkhead` table of
/// a pipeline's settings:
///
/// ```toml
/// [payments-api.bulkhead]
/// max_concurrent = 100
/// max_queued = 0
/// ```
///
/// A queued attempt waits within its attempt timeout, so `attempt_timeout_ms` bounds the wait.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct BulkheadSettings {
    /// How many attempts may run at once, across the pipeline's clones: 100 by default.
    pub max_concurrent: u32,

    /// How many attempts may wait for a slot when every one is taken: 0 by default, so an attempt
    /// that finds none free is rejected at once.
    pub max_queued: u32,
}

impl BulkheadSettings {
    /// Fails on the first setting out of range, naming it.
    fn validate(&self) -> Result<(), SettingsError> {
        let most = usize::try_from(self.max_concurrent)
            .is_ok_and(|max_concurrent| max_concurrent <= Semaphore::MAX_PERMITS);
        match self.max_concurrent {
            0 => Err(SettingsError::new(
                "bulkhead.max_concurrent",
                "is 0; use `None` for the bulkhead to turn it off",
            )),
            max_concurrent if !most => Err(SettingsError::new(
                "bulkhead.max_concurrent",
                format!(
                    "is {max_concurrent}; the most a bulkhead holds is {}",
                    Semaphore::MAX_PERMITS
                ),
            )),
            _ => Ok(()),
        }
    }
}

// A starting point that caps a runaway dependency without queueing: tune it to the connections
// or the concurrency the dependency is known to take.
impl Default for BulkheadSettings {
    fn default() -> Self {
        Self {
            max_concurrent: 100,
            max_queued: 0,
        }
    }
}

/// A pipeline's settings. Build them from [`default`](Default::default) and set fields on it, or
/// read them from a config file, where they sit under the pipeline's name:
///
/// ```toml
/// [payments-api]
/// total_timeout_ms = 30000
/// attempt_timeout_ms = 8000
///
/// [payments-api.retry]
/// max_attempts = 3
/// ```
///
/// An unknown field fails to deserialize, so a misspelled setting can't silently keep its default.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct PipelineSettings {
    /// How long a call may take in all, every attempt and every wait between them included: 30
    /// seconds by default. `None` lets a call run for as long as its attempts take.
    pub total_timeout_ms: Option<u64>,

    /// How long one attempt may take: 8 seconds by default. `None` bounds an attempt only by the
    /// total timeout. It must be under `total_timeout_ms` divided by `retry.max_attempts`, or the
    /// total timeout would cut the last attempt short.
    pub attempt_timeout_ms: Option<u64>,

    /// How a call that failed transiently is retried: [`RetrySettings::default`] by default.
    /// `None`, or a `max_attempts` of 1, makes no retries.
    pub retry: Option<RetrySettings>,

    /// When the circuit breaker stops letting attempts through: off (`None`) by default. Turn it
    /// on with [`CircuitBreakerSettings::default`] or a `circuit_breaker` table.
    pub circuit_breaker: Option<CircuitBreakerSettings>,

    /// How many attempts may run at once: off (`None`) by default. Turn it on with
    /// [`BulkheadSettings::default`] or a `bulkhead` table.
    pub bulkhead: Option<BulkheadSettings>,
}

impl PipelineSettings {
    /// Fails on the first setting out of range, naming it.
    pub fn validate(&self) -> Result<(), SettingsError> {
        check_duration(
            "total_timeout_ms",
            self.total_timeout_ms,
            "use `None` to turn the total timeout off",
        )?;
        check_duration(
            "attempt_timeout_ms",
            self.attempt_timeout_ms,
            "use `None` to turn the attempt timeout off",
        )?;

        if let Some(retry) = &self.retry {
            retry.validate()?;
        }
        if let Some(breaker) = &self.circuit_breaker {
            breaker.validate()?;
        }
        if let Some(bulkhead) = &self.bulkhead {
            bulkhead.validate()?;
        }

        let attempts = self.retry.as_ref().map_or(1, |retry| retry.max_attempts);
        if let (Some(attempt), Some(total)) = (self.attempt_timeout_ms, self.total_timeout_ms)
            && u128::from(attempt) * u128::from(attempts) >= u128::from(total)
        {
            return Err(SettingsError::new(
                "attempt_timeout_ms",
                format!(
                    "is {attempt} ms, not under `total_timeout_ms` ({total} ms) divided by \
                     `retry.max_attempts` ({attempts})"
                ),
            ));
        }

        Ok(())
    }

    /// The total timeout as a [`Duration`].
    pub(crate) fn total_timeout(&self) -> Option<Duration> {
        self.total_timeout_ms.map(Duration::from_millis)
    }

    /// The attempt timeout as a [`Duration`].
    pub(crate) fn attempt_timeout(&self) -> Option<Duration> {
        self.attempt_timeout_ms.map(Duration::from_millis)
    }
}

// Starting points, to be tuned per dependency from its real latencies.
impl Default for PipelineSettings {
    fn default() -> Self {
        Self {
            total_timeout_ms: Some(30_000),
            attempt_timeout_ms: Some(8_000),
            retry: Some(RetrySettings::default()),
            circuit_breaker: None,
            bulkhead: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_valid() {
        PipelineSettings::default().validate().unwrap();
    }

    #[test]
    fn a_zero_timeout_is_rejected_by_name() {
        let settings = PipelineSettings {
            total_timeout_ms: Some(0),
            ..PipelineSettings::default()
        };

        let error = settings.validate().unwrap_err();

        assert_eq!(error.field(), "total_timeout_ms");
    }

    #[test]
    fn a_timeout_over_a_year_is_rejected() {
        let settings = PipelineSettings {
            total_timeout_ms: None,
            attempt_timeout_ms: Some(MAX_DURATION_MS + 1),
            ..PipelineSettings::default()
        };

        assert_eq!(
            settings.validate().unwrap_err().field(),
            "attempt_timeout_ms"
        );
    }

    #[test]
    fn an_attempt_timeout_not_under_the_total_is_rejected() {
        let settings = PipelineSettings {
            total_timeout_ms: Some(10_000),
            attempt_timeout_ms: Some(10_000),
            retry: None,
            ..PipelineSettings::default()
        };

        assert_eq!(
            settings.validate().unwrap_err().field(),
            "attempt_timeout_ms"
        );
    }

    #[test]
    fn either_timeout_can_be_turned_off() {
        let settings = PipelineSettings {
            total_timeout_ms: None,
            attempt_timeout_ms: None,
            ..PipelineSettings::default()
        };

        settings.validate().unwrap();
    }

    fn with_retry(retry: RetrySettings) -> PipelineSettings {
        PipelineSettings {
            retry: Some(retry),
            ..PipelineSettings::default()
        }
    }

    #[test]
    fn an_attempt_timeout_not_under_the_total_divided_by_the_attempts_is_rejected() {
        let settings = PipelineSettings {
            total_timeout_ms: Some(30_000),
            attempt_timeout_ms: Some(10_000),
            ..PipelineSettings::default()
        };

        assert_eq!(
            settings.validate().unwrap_err().field(),
            "attempt_timeout_ms"
        );
    }

    #[test]
    fn retries_can_be_turned_off() {
        let settings = PipelineSettings {
            retry: None,
            ..PipelineSettings::default()
        };

        settings.validate().unwrap();
    }

    #[test]
    fn zero_attempts_are_rejected() {
        let settings = with_retry(RetrySettings {
            max_attempts: 0,
            ..RetrySettings::default()
        });

        assert_eq!(
            settings.validate().unwrap_err().field(),
            "retry.max_attempts"
        );
    }

    #[test]
    fn a_base_delay_over_the_max_delay_is_rejected() {
        let settings = with_retry(RetrySettings {
            base_delay_ms: 6_000,
            ..RetrySettings::default()
        });

        assert_eq!(
            settings.validate().unwrap_err().field(),
            "retry.base_delay_ms"
        );
    }

    #[test]
    fn a_zero_delay_is_rejected_by_name() {
        let settings = with_retry(RetrySettings {
            max_delay_ms: 0,
            ..RetrySettings::default()
        });

        assert_eq!(
            settings.validate().unwrap_err().field(),
            "retry.max_delay_ms"
        );
    }

    #[test]
    fn a_budget_ratio_outside_zero_to_one_is_rejected() {
        for budget_ratio in [0.0, 1.0, -0.1, f64::NAN] {
            let settings = with_retry(RetrySettings {
                budget_ratio,
                ..RetrySettings::default()
            });

            assert_eq!(
                settings.validate().unwrap_err().field(),
                "retry.budget_ratio"
            );
        }
    }

    #[test]
    fn retry_settings_read_from_json_keep_unset_defaults() {
        let settings: PipelineSettings =
            serde_json::from_str(r#"{ "retry": { "max_attempts": 5, "jitter": "none" } }"#)
                .unwrap();

        let retry = settings.retry.unwrap();
        assert_eq!(retry.max_attempts, 5);
        assert_eq!(retry.jitter, Jitter::None);
        assert_eq!(retry.base_delay_ms, 100);
    }

    #[test]
    fn an_unknown_retry_setting_fails_to_deserialize() {
        let read = serde_json::from_str::<PipelineSettings>(r#"{ "retry": { "attempts": 5 } }"#);

        assert!(read.is_err());
    }

    #[test]
    fn settings_read_from_json_keep_unset_defaults() {
        let settings: PipelineSettings =
            serde_json::from_str(r#"{ "total_timeout_ms": 10000 }"#).unwrap();

        assert_eq!(settings.total_timeout_ms, Some(10_000));
        assert_eq!(settings.attempt_timeout_ms, Some(8_000));
    }

    #[test]
    fn an_unknown_setting_fails_to_deserialize() {
        let read = serde_json::from_str::<PipelineSettings>(r#"{ "total_timeout": 10000 }"#);

        assert!(read.is_err());
    }

    fn with_breaker(breaker: CircuitBreakerSettings) -> PipelineSettings {
        PipelineSettings {
            circuit_breaker: Some(breaker),
            ..PipelineSettings::default()
        }
    }

    #[test]
    fn the_breaker_defaults_are_valid() {
        with_breaker(CircuitBreakerSettings::default())
            .validate()
            .unwrap();
    }

    #[test]
    fn a_failure_ratio_outside_zero_to_one_is_rejected() {
        for failure_ratio in [0.0, 1.1, f64::NAN] {
            let settings = with_breaker(CircuitBreakerSettings {
                failure_ratio,
                ..CircuitBreakerSettings::default()
            });

            assert_eq!(
                settings.validate().unwrap_err().field(),
                "circuit_breaker.failure_ratio"
            );
        }
    }

    #[test]
    fn zero_min_attempts_are_rejected() {
        let settings = with_breaker(CircuitBreakerSettings {
            min_attempts: 0,
            ..CircuitBreakerSettings::default()
        });

        assert_eq!(
            settings.validate().unwrap_err().field(),
            "circuit_breaker.min_attempts"
        );
    }

    #[test]
    fn a_zero_break_is_rejected_by_name() {
        let settings = with_breaker(CircuitBreakerSettings {
            break_ms: 0,
            ..CircuitBreakerSettings::default()
        });

        assert_eq!(
            settings.validate().unwrap_err().field(),
            "circuit_breaker.break_ms"
        );
    }

    #[test]
    fn breaker_settings_read_from_json_keep_unset_defaults() {
        let settings: PipelineSettings =
            serde_json::from_str(r#"{ "circuit_breaker": { "min_attempts": 20 } }"#).unwrap();

        let breaker = settings.circuit_breaker.unwrap();
        assert_eq!(breaker.min_attempts, 20);
        assert_eq!(breaker.break_ms, 30_000);
    }

    #[test]
    fn zero_concurrent_attempts_are_rejected() {
        let settings = PipelineSettings {
            bulkhead: Some(BulkheadSettings {
                max_concurrent: 0,
                ..BulkheadSettings::default()
            }),
            ..PipelineSettings::default()
        };

        assert_eq!(
            settings.validate().unwrap_err().field(),
            "bulkhead.max_concurrent"
        );
    }

    #[test]
    fn bulkhead_settings_read_from_json_keep_unset_defaults() {
        let settings: PipelineSettings =
            serde_json::from_str(r#"{ "bulkhead": { "max_queued": 50 } }"#).unwrap();

        let bulkhead = settings.bulkhead.unwrap();
        assert_eq!(bulkhead.max_queued, 50);
        assert_eq!(bulkhead.max_concurrent, 100);
    }
}
