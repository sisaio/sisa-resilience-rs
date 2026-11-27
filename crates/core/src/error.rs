//! The errors a pipeline returns.

use std::fmt;

/// Which timeout ended a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum TimeoutKind {
    /// The whole call's budget, `total_timeout_ms`.
    Total,
    /// One attempt's budget, `attempt_timeout_ms`.
    Attempt,
}

// The setting's own word, as the error message and the metrics name it.
impl fmt::Display for TimeoutKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Total => "total",
            Self::Attempt => "attempt",
        })
    }
}

/// What a call through a pipeline returns instead of its value: the operation's own error, or why
/// a strategy stopped it.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ResilienceError<E> {
    /// The operation's own error, from its last attempt.
    #[error(transparent)]
    Inner(E),

    /// A timeout elapsed before the operation finished; the attempt running then was dropped.
    #[error("the {kind} timeout elapsed")]
    #[non_exhaustive]
    Timeout {
        /// The timeout that elapsed.
        kind: TimeoutKind,
    },

    /// The circuit breaker is open, so the attempt was rejected without running the operation,
    /// and the call ended there.
    #[error("the circuit is open")]
    CircuitOpen,

    /// Every bulkhead slot was taken and its queue full, so the attempt was rejected without
    /// running the operation, and the call ended there.
    #[error("the bulkhead is full")]
    BulkheadFull,
}

impl<E> ResilienceError<E> {
    /// The operation's own error, if that is what this is.
    pub fn into_inner(self) -> Option<E> {
        match self {
            Self::Inner(error) => Some(error),
            Self::Timeout { .. } | Self::CircuitOpen | Self::BulkheadFull => None,
        }
    }

    /// A timeout of `kind`.
    pub(crate) fn timeout(kind: TimeoutKind) -> Self {
        Self::Timeout { kind }
    }
}

/// A pipeline name or setting that is out of range, such as an `attempt_timeout_ms` of `0`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{field}` {reason}")]
pub struct SettingsError {
    field: &'static str,
    reason: String,
}

impl SettingsError {
    /// A setting that is out of range, and why.
    pub(crate) fn new(field: &'static str, reason: impl Into<String>) -> Self {
        Self {
            field,
            reason: reason.into(),
        }
    }

    /// The setting, such as `attempt_timeout_ms`, or `name` for the pipeline's name.
    pub fn field(&self) -> &'static str {
        self.field
    }

    /// What is wrong with its value.
    pub fn reason(&self) -> &str {
        &self.reason
    }
}
