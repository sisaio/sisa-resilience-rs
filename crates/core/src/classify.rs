//! What a call's result means for the strategies.

use std::time::Duration;

/// What a call's result means: success, a failure worth retrying, or one that isn't.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Outcome {
    /// The call did what it was asked.
    Success,

    /// The call failed in a way that may pass, such as a dropped connection or an HTTP 503.
    #[non_exhaustive]
    Transient {
        /// How long the dependency asked callers to wait first, such as a `Retry-After` header.
        retry_after: Option<Duration>,
    },

    /// The call failed in a way another attempt won't fix, such as an HTTP 400.
    Permanent,
}

impl Outcome {
    /// A transient failure, with the wait the dependency asked for, if any.
    pub fn transient(retry_after: impl Into<Option<Duration>>) -> Self {
        Self::Transient {
            retry_after: retry_after.into(),
        }
    }
}

/// Decides what a call's result means. A closure from `&Result<T, E>` to [`Outcome`] is one:
///
/// ```
/// use sisa_resilience_core::{Classify, Outcome};
///
/// let classify = |result: &Result<u16, std::io::Error>| match result {
///     Ok(500..) => Outcome::transient(None),
///     Ok(_) => Outcome::Success,
///     Err(_) => Outcome::transient(None),
/// };
///
/// assert_eq!(classify.classify(&Ok(503)), Outcome::transient(None));
/// ```
pub trait Classify<T, E>: Send + Sync + 'static {
    /// What `result` means for the strategies.
    fn classify(&self, result: &Result<T, E>) -> Outcome;
}

// Any closure over the result, so a one-off rule needs no type of its own.
impl<T, E, F> Classify<T, E> for F
where
    F: Fn(&Result<T, E>) -> Outcome + Send + Sync + 'static,
{
    fn classify(&self, result: &Result<T, E>) -> Outcome {
        self(result)
    }
}
