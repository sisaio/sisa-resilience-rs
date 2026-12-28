//! The pipeline: a named set of strategies that every call to one dependency goes through.

use std::{
    fmt,
    sync::{Arc, LazyLock},
    task::Poll,
};

use opentelemetry::KeyValue;
use tokio::time::Instant;
use tracing::Instrument;

use crate::{
    Attempt, Classify, Outcome, PipelineSettings, ResilienceError, SettingsError, TimeoutKind,
    breaker::CircuitBreaker,
    bulkhead::Bulkhead,
    metrics::{self, CallOutcome, ExhaustedCause, METRICS, RejectedBy, RetryReason},
    retry::{self, RetryBudget},
};

/// Tokio polls work before its timer. After a wait, let the timer win a tie without
/// registering a timer for work that finishes on the first poll.
async fn before<F: Future>(deadline: Option<Instant>, work: F) -> Option<F::Output> {
    let mut work = std::pin::pin!(work);
    let Some(end) = deadline else {
        return Some(work.await);
    };
    let first = std::future::poll_fn(|context| Poll::Ready(work.as_mut().poll(context))).await;
    if let Poll::Ready(value) = first {
        return Some(value);
    }

    let mut timer = std::pin::pin!(tokio::time::sleep_until(end));
    let mut register = true;
    std::future::poll_fn(|context| {
        // Timer registration can round up to the next tick or run out of Tokio's poll budget.
        if Instant::now() >= end || timer.as_mut().poll(context).is_ready() {
            Poll::Ready(None)
        } else if register {
            // Work was already polled above. Only register the timer on this poll.
            register = false;
            Poll::Pending
        } else {
            work.as_mut().poll(context).map(Some)
        }
    })
    .await
}

/// The retry budget for `settings`; a pipeline that doesn't retry never touches it.
fn budget_for(settings: &PipelineSettings) -> Arc<RetryBudget> {
    let ratio = settings
        .retry
        .as_ref()
        .map_or(0.0, |retry| retry.budget_ratio);
    Arc::new(RetryBudget::new(ratio))
}

/// The bulkhead for `settings`, when they turn it on.
fn bulkhead_for(settings: &PipelineSettings) -> Option<Arc<Bulkhead>> {
    settings
        .bulkhead
        .as_ref()
        .map(|bulkhead| Arc::new(Bulkhead::new(bulkhead)))
}

/// The circuit breaker for `settings`, when they turn it on.
fn breaker_for(
    settings: &PipelineSettings,
    name: &Arc<str>,
    attribute: &KeyValue,
) -> Option<Arc<CircuitBreaker>> {
    let breaker = settings.circuit_breaker.clone()?;
    Some(Arc::new(CircuitBreaker::new(
        breaker,
        Arc::clone(name),
        attribute.clone(),
    )))
}

/// A named set of strategies that every call to one dependency goes through. Build one per
/// dependency when the service starts, and clone it to share it: every clone shares the same
/// state, such as the retry budget, the circuit breaker and the bulkhead, so every call to the
/// dependency counts against it.
///
/// The strategies always run in this order, outermost first, whatever order the settings list them
/// in:
///
/// 1. The total timeout (`total_timeout_ms`): the whole call, every attempt and wait included.
/// 2. Retry (`retry`): another attempt after an attempt fails transiently or runs past its
///    timeout, while attempts, the retry budget and the total timeout allow.
/// 3. The circuit breaker (`circuit_breaker`): rejects the attempt while too many recent ones
///    failed, ending the call with [`ResilienceError::CircuitOpen`].
/// 4. The attempt timeout (`attempt_timeout_ms`): one attempt.
/// 5. The bulkhead (`bulkhead`): caps the attempts in flight, rejecting one that finds every slot
///    taken and its queue full with [`ResilienceError::BulkheadFull`].
///
/// `C` decides what each result means, through [`Classify`].
///
/// ```
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
/// use sisa_resilience_core::{Outcome, Pipeline, PipelineSettings};
///
/// let classify = |result: &Result<String, std::io::Error>| match result {
///     Ok(_) => Outcome::Success,
///     Err(_) => Outcome::transient(None),
/// };
///
/// let mut settings = PipelineSettings::default();
/// settings.attempt_timeout_ms = Some(2_000);
///
/// let users = Pipeline::new("users-api", classify)?.with_settings(settings)?;
///
/// let name = users
///     .execute(async |_attempt| Ok::<_, std::io::Error>("Ada".to_string()))
///     .await?;
///
/// assert_eq!(name, "Ada");
/// # Ok(())
/// # }
/// ```
pub struct Pipeline<C> {
    name: Arc<str>,
    /// The `pipeline` attribute every metric carries, built once from the name.
    attribute: KeyValue,
    settings: PipelineSettings,
    classify: Arc<C>,
    budget: Arc<RetryBudget>,
    breaker: Option<Arc<CircuitBreaker>>,
    bulkhead: Option<Arc<Bulkhead>>,
}

impl<C> Pipeline<C> {
    /// A pipeline named `name` with the default settings. The name tells pipelines apart in
    /// metrics and traces, so keep names a fixed set, one per dependency, such as `payments-api`.
    /// Fails when `name` is empty.
    ///
    /// The first pipeline built creates the metric instruments, from the OpenTelemetry meter
    /// provider installed then, so install it first.
    pub fn new(name: &str, classify: C) -> Result<Self, SettingsError> {
        if name.is_empty() {
            return Err(SettingsError::new("name", "is empty"));
        }

        let name: Arc<str> = name.into();
        LazyLock::force(&METRICS);

        let settings = PipelineSettings::default();
        let attribute = metrics::pipeline_attribute(&name);
        Ok(Self {
            budget: budget_for(&settings),
            breaker: breaker_for(&settings, &name, &attribute),
            bulkhead: bulkhead_for(&settings),
            attribute,
            name,
            settings,
            classify: Arc::new(classify),
        })
    }

    /// The pipeline with `settings` instead, once they pass
    /// [`validate`](PipelineSettings::validate), and a new retry budget, circuit breaker and
    /// bulkhead. Clones made before keep the settings and the strategies' state they had.
    pub fn with_settings(mut self, settings: PipelineSettings) -> Result<Self, SettingsError> {
        settings.validate()?;
        self.budget = budget_for(&settings);
        self.breaker = breaker_for(&settings, &self.name, &self.attribute);
        self.bulkhead = bulkhead_for(&settings);
        self.settings = settings;
        Ok(self)
    }

    /// The pipeline's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The pipeline's settings.
    pub fn settings(&self) -> &PipelineSettings {
        &self.settings
    }

    /// Runs `operation` through the strategies and returns what its last attempt returned, or why a
    /// strategy stopped it. The operation gets the [`Attempt`] it runs as.
    ///
    /// An attempt whose result the classifier calls [`Outcome::Transient`], or that runs past the
    /// attempt timeout, is tried again after a wait, at least as long as the `retry_after` it
    /// carries. No retry is made past `retry.max_attempts`, when the retry budget is spent, or when
    /// the wait would reach the total timeout. The call then returns the last attempt's result.
    /// Otherwise the pipeline drops the result before waiting. It refunds the reserved retry if
    /// the call ends before the operation starts again. A timeout wins when the timer and the
    /// waiting work become ready together.
    ///
    /// While the circuit breaker is open, an attempt is rejected without running the operation,
    /// and the call returns [`ResilienceError::CircuitOpen`] without retrying. So is an attempt
    /// that finds the bulkhead full, with [`ResilienceError::BulkheadFull`].
    ///
    /// A timeout drops the attempt's future, and a retry runs the operation again, so only wrap
    /// operations that can stop at any `.await` and run twice without harm, such as a read or an
    /// idempotent write.
    #[tracing::instrument(
        name = "pipeline execute",
        skip_all,
        fields(pipeline = %self.name, otel.status_code = tracing::field::Empty)
    )]
    pub async fn execute<T, E, F, Fut>(&self, mut operation: F) -> Result<T, ResilienceError<E>>
    where
        C: Classify<T, E>,
        F: FnMut(Attempt) -> Fut,
        Fut: Future<Output = Result<T, E>>,
    {
        let started = Instant::now();
        let deadline = self
            .settings
            .total_timeout()
            .map(|timeout| started + timeout);
        let attempts = self.attempts(&mut operation, deadline);

        let (result, ended) = match before(deadline, attempts).await {
            Some((result, outcome)) => {
                let ended = match &result {
                    Err(ResilienceError::Timeout { .. }) => CallOutcome::Timeout,
                    Err(ResilienceError::CircuitOpen | ResilienceError::BulkheadFull) => {
                        CallOutcome::Rejected
                    }
                    _ => outcome.into(),
                };
                (result, ended)
            }
            None => {
                tracing::debug!("total timeout elapsed");
                METRICS.timed_out(&self.attribute, TimeoutKind::Total);
                (
                    Err(ResilienceError::timeout(TimeoutKind::Total)),
                    CallOutcome::Timeout,
                )
            }
        };
        METRICS.called(&self.attribute, started.elapsed(), ended);
        if result.is_err() {
            tracing::Span::current().record("otel.status_code", "ERROR");
        }

        result
    }

    /// Runs the attempts of `operation`, retrying while the retry settings, the budget and
    /// `deadline` allow, and returns the last attempt's result with what it means.
    async fn attempts<T, E, F, Fut>(
        &self,
        operation: &mut F,
        deadline: Option<Instant>,
    ) -> (Result<T, ResilienceError<E>>, Outcome)
    where
        C: Classify<T, E>,
        F: FnMut(Attempt) -> Fut,
        Fut: Future<Output = Result<T, E>>,
    {
        let Some(settings) = &self.settings.retry else {
            return self.attempt(operation, 1, deadline, None).await;
        };
        self.budget.deposit();

        let mut number = 1;
        let mut retrying = None;
        loop {
            let (result, outcome) = self
                .attempt(operation, number, deadline, retrying.take())
                .await;
            let Outcome::Transient { retry_after, .. } = outcome else {
                return (result, outcome);
            };

            let wait = retry::delay(settings, number, retry_after);
            let reservation = if number >= settings.max_attempts {
                Err(ExhaustedCause::Attempts)
            } else if deadline
                .is_some_and(|end| wait >= end.saturating_duration_since(Instant::now()))
            {
                Err(ExhaustedCause::Deadline)
            } else {
                self.budget.reserve().ok_or(ExhaustedCause::Budget)
            };
            let reservation = match reservation {
                Ok(token) => token,
                Err(cause) => {
                    tracing::debug!(pipeline = %self.name, attempt = number, ?cause, "retries stopped");
                    METRICS.exhausted(&self.attribute, cause);
                    return (result, outcome);
                }
            };

            let reason = match result {
                Err(ResilienceError::Timeout { .. }) => RetryReason::Timeout,
                _ => RetryReason::Transient,
            };
            tracing::debug!(pipeline = %self.name, attempt = number, ?wait, "retrying");
            drop(result);
            retrying = Some((reservation, reason));
            retry::sleep(wait).await;
            number += 1;
        }
    }

    /// Runs attempt `number` of `operation` through the circuit breaker, under the attempt
    /// timeout and through the bulkhead, in its own debug span, and returns its result with what it means. An attempt
    /// that runs past its timeout is transient: the next one may be faster. A rejected attempt is
    /// permanent, so the call ends with it.
    async fn attempt<T, E, F, Fut>(
        &self,
        operation: &mut F,
        number: u32,
        deadline: Option<Instant>,
        retrying: Option<(retry::Reservation<'_>, RetryReason)>,
    ) -> (Result<T, ResilienceError<E>>, Outcome)
    where
        C: Classify<T, E>,
        F: FnMut(Attempt) -> Fut,
        Fut: Future<Output = Result<T, E>>,
    {
        let span =
            tracing::debug_span!("pipeline attempt", pipeline = %self.name, attempt = number);

        async {
            let permit = match self.breaker.as_deref().map(CircuitBreaker::enter) {
                Some(None) => {
                    tracing::debug!("circuit open; attempt rejected");
                    METRICS.rejected(&self.attribute, RejectedBy::Breaker);
                    return (Err(ResilienceError::CircuitOpen), Outcome::Permanent);
                }
                Some(permit) => permit,
                None => None,
            };

            // The operation's result, or `None` when the bulkhead rejected the attempt.
            let attempt = Attempt::new(number, deadline);
            let run = async {
                let _slot = match &self.bulkhead {
                    Some(bulkhead) => Some(bulkhead.enter().await?),
                    None => None,
                };
                if let Some((reservation, reason)) = retrying {
                    reservation.spend();
                    METRICS.retried(&self.attribute, reason);
                }
                Some(operation(attempt).await)
            };

            let end = self
                .settings
                .attempt_timeout()
                .map(|timeout| Instant::now() + timeout);
            let Some(ran) = before(end, run).await else {
                tracing::debug!("attempt timeout elapsed");
                METRICS.timed_out(&self.attribute, TimeoutKind::Attempt);
                if let Some(permit) = permit {
                    permit.record(true);
                }
                return (
                    Err(ResilienceError::timeout(TimeoutKind::Attempt)),
                    Outcome::transient(None),
                );
            };
            let Some(result) = ran else {
                tracing::debug!("bulkhead full; attempt rejected");
                METRICS.rejected(&self.attribute, RejectedBy::Bulkhead);
                return (Err(ResilienceError::BulkheadFull), Outcome::Permanent);
            };

            let outcome = self.classify.classify(&result);
            tracing::debug!(?outcome, "attempt finished");
            if let Some(permit) = permit {
                permit.record(matches!(outcome, Outcome::Transient { .. }));
            }

            (result.map_err(ResilienceError::Inner), outcome)
        }
        .instrument(span)
        .await
    }
}

// Shares the name, the settings, the classifier and every strategy's state; needs no `Clone` on
// the classifier.
impl<C> Clone for Pipeline<C> {
    fn clone(&self) -> Self {
        Self {
            name: Arc::clone(&self.name),
            attribute: self.attribute.clone(),
            settings: self.settings.clone(),
            classify: Arc::clone(&self.classify),
            budget: Arc::clone(&self.budget),
            breaker: self.breaker.clone(),
            bulkhead: self.bulkhead.clone(),
        }
    }
}

// The name and settings; a classifier is often a closure, which has no `Debug`.
impl<C> fmt::Debug for Pipeline<C> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Pipeline")
            .field("name", &self.name)
            .field("settings", &self.settings)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Outcome;

    fn any_error_is_transient(result: &Result<u32, &'static str>) -> Outcome {
        match result {
            Ok(_) => Outcome::Success,
            Err(_) => Outcome::transient(None),
        }
    }

    #[test]
    fn an_empty_name_is_rejected() {
        let error = Pipeline::new("", any_error_is_transient).unwrap_err();

        assert_eq!(error.field(), "name");
    }

    #[test]
    fn invalid_settings_are_rejected() {
        let settings = PipelineSettings {
            attempt_timeout_ms: Some(0),
            ..PipelineSettings::default()
        };

        let error = Pipeline::new("users-api", any_error_is_transient)
            .unwrap()
            .with_settings(settings)
            .unwrap_err();

        assert_eq!(error.field(), "attempt_timeout_ms");
    }

    #[test]
    fn debug_shows_the_name_and_settings() {
        let pipeline = Pipeline::new("users-api", any_error_is_transient).unwrap();

        let shown = format!("{pipeline:?}");

        assert!(shown.contains("users-api"));
        assert!(shown.contains("total_timeout_ms"));
    }

    #[tokio::test]
    async fn the_attempt_is_numbered_from_one() {
        let pipeline = Pipeline::new("users-api", any_error_is_transient).unwrap();

        let number = pipeline
            .execute(async |attempt| Ok(attempt.number()))
            .await
            .unwrap();

        assert_eq!(number, 1);
    }

    #[tokio::test]
    async fn the_operations_error_comes_back_as_inner() {
        let pipeline = Pipeline::new("users-api", any_error_is_transient).unwrap();

        let error = pipeline
            .execute(async |_attempt| Err("refused"))
            .await
            .unwrap_err();

        assert_eq!(error.into_inner(), Some("refused"));
    }
}
