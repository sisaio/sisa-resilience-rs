//! A pipeline's settings, its retry settings, and the 365-day limit on durations.

use std::time::Duration;

use serde::{Deserialize, Serialize};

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
    /// most 10 retries, which a new pipeline starts with.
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
}
