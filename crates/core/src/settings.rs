//! A pipeline's settings, and the 365-day limit on durations.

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

/// A pipeline's settings. Build them from [`default`](Default::default) and set fields on it, or
/// read them from a config file, where they sit under the pipeline's name:
///
/// ```toml
/// [payments-api]
/// total_timeout_ms = 30000
/// attempt_timeout_ms = 8000
/// ```
///
/// An unknown field fails to deserialize, so a misspelled setting can't silently keep its default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct PipelineSettings {
    /// How long a call may take in all, every attempt and every wait between them included: 30
    /// seconds by default. `None` lets a call run for as long as its attempts take.
    pub total_timeout_ms: Option<u64>,

    /// How long one attempt may take: 8 seconds by default. `None` bounds an attempt only by the
    /// total timeout. It must be under `total_timeout_ms`, or the total timeout would always fire
    /// first.
    pub attempt_timeout_ms: Option<u64>,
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

        if let (Some(attempt), Some(total)) = (self.attempt_timeout_ms, self.total_timeout_ms)
            && attempt >= total
        {
            return Err(SettingsError::new(
                "attempt_timeout_ms",
                format!("is {attempt} ms, not under `total_timeout_ms` ({total} ms)"),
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
        };

        settings.validate().unwrap();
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
