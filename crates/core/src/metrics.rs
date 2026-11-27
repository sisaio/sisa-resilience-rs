//! The metrics pipelines record, through the [OpenTelemetry](https://opentelemetry.io) metrics
//! API under the meter `sisa-resilience`. Nothing is recorded until the application installs an
//! OpenTelemetry SDK meter provider, for example one that pushes over OTLP. Install it before
//! building the first pipeline: the instruments are created then, from the provider installed at
//! that time.
//!
//! | Metric | Type | What it counts |
//! | --- | --- | --- |
//! | `sisa.resilience.retries` | counter | Attempts a pipeline started again, with `reason` `transient` for a result its classifier called transient or `timeout` for an attempt timeout |
//! | `sisa.resilience.retries.exhausted` | counter | Calls that failed with retries left to want but none allowed, with `cause` `attempts` when `max_attempts` ran out, `budget` when the retry budget was empty, or `deadline` when the next attempt couldn't start before the total timeout |
//! | `sisa.resilience.timeouts` | counter | Timeouts that elapsed, with `kind` `total` for the whole call or `attempt` for one attempt |
//! | `sisa.resilience.call.duration` | histogram, seconds | How long each `execute` took, with `outcome`: `success`, `transient` or `permanent` as the classifier called the last attempt's result, or `timeout` when a timeout ended the call |
//!
//! Every metric has a `pipeline` attribute with the pipeline's name. Each name keeps its series in
//! the SDK for the life of the process, so keep pipeline names a fixed set, one per dependency,
//! and never put a request's data in a name.
//!
//! An attempt that times out and is retried counts once in `timeouts`, with `kind` `attempt`, and
//! once in `retries`, with `reason` `timeout`. Count calls with the duration histogram's count.
//!
//! A setup at startup, with the OpenTelemetry SDK and an OTLP exporter:
//!
//! ```ignore
//! use opentelemetry::global;
//! use opentelemetry_sdk::metrics::SdkMeterProvider;
//!
//! let exporter = opentelemetry_otlp::MetricExporter::builder().with_http().build()?;
//! global::set_meter_provider(SdkMeterProvider::builder().with_periodic_exporter(exporter).build());
//! ```

use std::{
    sync::{Arc, LazyLock},
    time::Duration,
};

use opentelemetry::{
    KeyValue, Value, global,
    metrics::{Counter, Histogram},
};

use crate::{Outcome, TimeoutKind};

/// Why a pipeline started an attempt again.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum RetryReason {
    /// The classifier called the attempt's result transient.
    Transient,
    /// The attempt timeout elapsed.
    Timeout,
}

impl RetryReason {
    fn as_str(self) -> &'static str {
        match self {
            Self::Transient => "transient",
            Self::Timeout => "timeout",
        }
    }
}

/// Why a call that wanted another attempt got none.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ExhaustedCause {
    /// `max_attempts` ran out.
    Attempts,
    /// The retry budget was empty.
    Budget,
    /// The next attempt couldn't start before the total timeout.
    Deadline,
}

impl ExhaustedCause {
    fn as_str(self) -> &'static str {
        match self {
            Self::Attempts => "attempts",
            Self::Budget => "budget",
            Self::Deadline => "deadline",
        }
    }
}

/// How a call through a pipeline ended, as the duration histogram's `outcome` names it.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum CallOutcome {
    /// The classifier called the last attempt's result a success.
    Success,
    /// The classifier called the last attempt's result transient.
    Transient,
    /// The classifier called the last attempt's result permanent.
    Permanent,
    /// A timeout ended the call.
    Timeout,
}

impl CallOutcome {
    fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Transient => "transient",
            Self::Permanent => "permanent",
            Self::Timeout => "timeout",
        }
    }
}

// The classifier's word for the last attempt's result.
impl From<Outcome> for CallOutcome {
    fn from(outcome: Outcome) -> Self {
        match outcome {
            Outcome::Success => Self::Success,
            Outcome::Transient { .. } => Self::Transient,
            Outcome::Permanent => Self::Permanent,
        }
    }
}

/// The `pipeline` attribute, sharing the name's string rather than copying it on every update.
#[doc(hidden)]
pub fn pipeline_attribute(pipeline: &Arc<str>) -> KeyValue {
    KeyValue::new("pipeline", Value::String(Arc::clone(pipeline).into()))
}

/// The instruments, each recorded through one method so the attribute names are written once.
#[doc(hidden)]
#[derive(Debug)]
pub struct ResilienceMetrics {
    retries: Counter<u64>,
    retries_exhausted: Counter<u64>,
    timeouts: Counter<u64>,
    call_duration: Histogram<f64>,
}

impl ResilienceMetrics {
    /// Counts one attempt `pipeline` started again, and why.
    pub fn retried(&self, pipeline: &KeyValue, reason: RetryReason) {
        self.retries.add(
            1,
            &[pipeline.clone(), KeyValue::new("reason", reason.as_str())],
        );
    }

    /// Counts one call that wanted another attempt and got none, and why.
    pub fn exhausted(&self, pipeline: &KeyValue, cause: ExhaustedCause) {
        self.retries_exhausted.add(
            1,
            &[pipeline.clone(), KeyValue::new("cause", cause.as_str())],
        );
    }

    /// Counts one timeout of `kind` that elapsed.
    pub fn timed_out(&self, pipeline: &KeyValue, kind: TimeoutKind) {
        let kind = match kind {
            TimeoutKind::Total => "total",
            TimeoutKind::Attempt => "attempt",
        };

        self.timeouts
            .add(1, &[pipeline.clone(), KeyValue::new("kind", kind)]);
    }

    /// Records how long one `execute` took, and how it ended.
    pub fn called(&self, pipeline: &KeyValue, duration: Duration, outcome: CallOutcome) {
        self.call_duration.record(
            duration.as_secs_f64(),
            &[pipeline.clone(), KeyValue::new("outcome", outcome.as_str())],
        );
    }
}

/// The instruments every pipeline records into.
#[doc(hidden)]
pub static METRICS: LazyLock<ResilienceMetrics> = LazyLock::new(|| {
    let meter = global::meter("sisa-resilience");

    ResilienceMetrics {
        retries: meter
            .u64_counter("sisa.resilience.retries")
            .with_description("Attempts a pipeline started again")
            .build(),
        retries_exhausted: meter
            .u64_counter("sisa.resilience.retries.exhausted")
            .with_description("Calls that wanted another attempt and got none")
            .build(),
        timeouts: meter
            .u64_counter("sisa.resilience.timeouts")
            .with_description("Timeouts that elapsed")
            .build(),
        call_duration: meter
            .f64_histogram("sisa.resilience.call.duration")
            .with_unit("s")
            .with_description("How long each call through a pipeline took")
            .with_boundaries(vec![
                0.001, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0,
            ])
            .build(),
    }
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_outcome_takes_the_classifiers_word() {
        assert_eq!(CallOutcome::from(Outcome::Success), CallOutcome::Success);
        assert_eq!(
            CallOutcome::from(Outcome::transient(None)),
            CallOutcome::Transient
        );
        assert_eq!(
            CallOutcome::from(Outcome::Permanent),
            CallOutcome::Permanent
        );
    }
}
