use std::time::Duration;

use sisa_resilience_core::{
    BulkheadSettings, CircuitBreakerSettings, Classify, Outcome, Pipeline, PipelineSettings,
    ResilienceError, TimeoutKind,
};
use sisa_resilience_testing::FakeDependency;

fn classify(result: &Result<&'static str, &'static str>) -> Outcome {
    match result {
        Ok(_) => Outcome::Success,
        Err(_) => Outcome::transient(None),
    }
}

/// A pipeline with no retries that runs one attempt at a time, with `max_queued` waiting.
fn pipeline(max_queued: u32) -> Pipeline<impl Classify<&'static str, &'static str>> {
    let mut bulkhead = BulkheadSettings::default();
    bulkhead.max_concurrent = 1;
    bulkhead.max_queued = max_queued;
    let mut settings = PipelineSettings::default();
    settings.attempt_timeout_ms = Some(5_000);
    settings.retry = None;
    settings.bulkhead = Some(bulkhead);

    Pipeline::new("users-api", classify)
        .and_then(|pipeline| pipeline.with_settings(settings))
        .expect("the test's settings are valid")
}

#[tokio::test(start_paused = true)]
async fn an_attempt_over_the_cap_is_rejected_without_running() {
    let pipeline = pipeline(0);
    let dependency = FakeDependency::new().then(Duration::from_secs(1), Ok("Ada"));

    let (first, second) = tokio::join!(
        pipeline.execute(async |_attempt| dependency.call().await),
        pipeline.execute(async |_attempt| dependency.call().await),
    );

    assert_eq!(first.unwrap(), "Ada");
    assert!(matches!(second, Err(ResilienceError::BulkheadFull)));
    assert_eq!(dependency.calls(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_queued_attempt_runs_once_a_slot_frees() {
    let pipeline = pipeline(1);
    let dependency = FakeDependency::new()
        .then(Duration::from_secs(1), Ok("Ada"))
        .then(Duration::ZERO, Ok("Grace"));

    let (first, second) = tokio::join!(
        pipeline.execute(async |_attempt| dependency.call().await),
        pipeline.execute(async |_attempt| dependency.call().await),
    );

    assert_eq!((first.unwrap(), second.unwrap()), ("Ada", "Grace"));
}

#[tokio::test(start_paused = true)]
async fn the_attempt_timeout_bounds_the_wait_in_the_queue() {
    let pipeline = pipeline(1);
    let dependency = FakeDependency::new().then(Duration::from_secs(10), Ok("late"));

    let (_first, second) = tokio::join!(
        pipeline.execute(async |_attempt| dependency.call().await),
        pipeline.execute(async |_attempt| dependency.call().await),
    );

    assert!(matches!(
        second,
        Err(ResilienceError::Timeout {
            kind: TimeoutKind::Attempt,
            ..
        })
    ));
}

#[tokio::test(start_paused = true)]
async fn a_rejection_is_not_a_failure_for_the_breaker() {
    let mut breaker = CircuitBreakerSettings::default();
    breaker.min_attempts = 1;
    let mut settings = pipeline(0).settings().clone();
    settings.circuit_breaker = Some(breaker);
    let pipeline = pipeline(0).with_settings(settings).unwrap();
    let dependency = FakeDependency::new()
        .then(Duration::from_secs(1), Ok("Ada"))
        .then(Duration::ZERO, Ok("Grace"));
    let (_first, rejected) = tokio::join!(
        pipeline.execute(async |_attempt| dependency.call().await),
        pipeline.execute(async |_attempt| dependency.call().await),
    );
    assert!(matches!(rejected, Err(ResilienceError::BulkheadFull)));

    let value = pipeline
        .execute(async |_attempt| dependency.call().await)
        .await;

    assert_eq!(value.unwrap(), "Grace");
}

#[tokio::test(start_paused = true)]
async fn a_slot_that_frees_after_the_attempt_deadline_cannot_start_the_operation() {
    let users = pipeline(1);
    let mut queued = std::pin::pin!(users.execute(async |_| panic!("expired attempt ran")));
    {
        let mut holder = std::pin::pin!(users.execute(|_| std::future::pending()));
        super::assert_pending(holder.as_mut()).await;
        super::assert_pending(queued.as_mut()).await;
        tokio::time::advance(Duration::from_secs(6)).await;
    }
    assert!(matches!(
        queued.await,
        Err(ResilienceError::Timeout {
            kind: TimeoutKind::Attempt,
            ..
        })
    ));
}
