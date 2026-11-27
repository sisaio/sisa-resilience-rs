//! The pipeline: a named set of strategies that every call to one dependency goes through.

use std::{
    fmt,
    sync::{Arc, LazyLock},
};

use opentelemetry::KeyValue;
use tokio::time::Instant;
use tracing::Instrument;

use crate::{
    Attempt, Classify, PipelineSettings, ResilienceError, SettingsError, TimeoutKind,
    metrics::{self, CallOutcome, METRICS},
};

/// A named set of strategies that every call to one dependency goes through. Build one per
/// dependency when the service starts, and clone it to share it: every clone shares the same
/// state, so later strategies such as a circuit breaker see every call.
///
/// The strategies always run in this order, outermost first, whatever order the settings list them
/// in:
///
/// 1. The total timeout (`total_timeout_ms`): the whole call, every attempt included.
/// 2. The attempt timeout (`attempt_timeout_ms`): one attempt.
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

        Ok(Self {
            attribute: metrics::pipeline_attribute(&name),
            name,
            settings: PipelineSettings::default(),
            classify: Arc::new(classify),
        })
    }

    /// The pipeline with `settings` instead, once they pass
    /// [`validate`](PipelineSettings::validate). Clones made before keep the settings they had.
    pub fn with_settings(mut self, settings: PipelineSettings) -> Result<Self, SettingsError> {
        settings.validate()?;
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
    /// A timeout drops the attempt's future, so only wrap operations that can stop at any `.await`
    /// without harm, such as a read or an idempotent write.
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
        let attempts = self.attempt(&mut operation, 1, deadline);

        let (result, outcome) = match deadline {
            Some(deadline) => tokio::time::timeout_at(deadline, attempts)
                .await
                .unwrap_or_else(|_elapsed| {
                    tracing::debug!("total timeout elapsed");
                    METRICS.timed_out(&self.attribute, TimeoutKind::Total);
                    (
                        Err(ResilienceError::timeout(TimeoutKind::Total)),
                        CallOutcome::Timeout,
                    )
                }),
            None => attempts.await,
        };

        METRICS.called(&self.attribute, started.elapsed(), outcome);
        if result.is_err() {
            tracing::Span::current().record("otel.status_code", "ERROR");
        }

        result
    }

    /// Runs attempt `number` of `operation` under the attempt timeout, in its own debug span, and
    /// classifies its result. Returns the result with how the call would end on it.
    async fn attempt<T, E, F, Fut>(
        &self,
        operation: &mut F,
        number: u32,
        deadline: Option<Instant>,
    ) -> (Result<T, ResilienceError<E>>, CallOutcome)
    where
        C: Classify<T, E>,
        F: FnMut(Attempt) -> Fut,
        Fut: Future<Output = Result<T, E>>,
    {
        let span =
            tracing::debug_span!("pipeline attempt", pipeline = %self.name, attempt = number);

        async {
            let attempt = Attempt::new(number, deadline);
            let result = match self.settings.attempt_timeout() {
                Some(timeout) => match tokio::time::timeout(timeout, operation(attempt)).await {
                    Ok(result) => result,
                    Err(_elapsed) => {
                        tracing::debug!("attempt timeout elapsed");
                        METRICS.timed_out(&self.attribute, TimeoutKind::Attempt);
                        return (
                            Err(ResilienceError::timeout(TimeoutKind::Attempt)),
                            CallOutcome::Timeout,
                        );
                    }
                },
                None => operation(attempt).await,
            };

            let outcome = self.classify.classify(&result);
            tracing::debug!(?outcome, "attempt finished");

            (result.map_err(ResilienceError::Inner), outcome.into())
        }
        .instrument(span)
        .await
    }
}

// Shares the name, the settings and the classifier; needs no `Clone` on the classifier.
impl<C> Clone for Pipeline<C> {
    fn clone(&self) -> Self {
        Self {
            name: Arc::clone(&self.name),
            attribute: self.attribute.clone(),
            settings: self.settings.clone(),
            classify: Arc::clone(&self.classify),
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
