use std::{cell::Cell, time::Duration};

use sisa_resilience_core::{
    Classify, Outcome, Pipeline, PipelineSettings, ResilienceError, TimeoutKind,
};
use sisa_resilience_testing::FakeDependency;

fn classify(result: &Result<&'static str, &'static str>) -> Outcome {
    match result {
        Ok(_) => Outcome::Success,
        Err(_) => Outcome::transient(None),
    }
}

fn pipeline(
    total_ms: Option<u64>,
    attempt_ms: Option<u64>,
) -> Pipeline<impl Classify<&'static str, &'static str>> {
    let mut settings = PipelineSettings::default();
    settings.total_timeout_ms = total_ms;
    settings.attempt_timeout_ms = attempt_ms;
    // One attempt per call, so each test's script has one answer.
    settings.retry = None;
    Pipeline::new("users-api", classify)
        .and_then(|pipeline| pipeline.with_settings(settings))
        .expect("the test's settings are valid")
}

fn timeout_kind(error: ResilienceError<&'static str>) -> Option<TimeoutKind> {
    match error {
        ResilienceError::Timeout { kind, .. } => Some(kind),
        _ => None,
    }
}

#[tokio::test(start_paused = true)]
async fn a_call_inside_both_timeouts_returns_its_value() {
    let dependency = FakeDependency::new().then(Duration::from_secs(1), Ok("Ada"));

    let value = pipeline(Some(30_000), Some(8_000))
        .execute(async |_attempt| dependency.call().await)
        .await
        .unwrap();

    assert_eq!(value, "Ada");
}

#[tokio::test(start_paused = true)]
async fn a_slow_attempt_fails_with_the_attempt_timeout() {
    let dependency = FakeDependency::new().then(Duration::from_secs(9), Ok("Ada"));

    let error = pipeline(Some(30_000), Some(8_000))
        .execute(async |_attempt| dependency.call().await)
        .await
        .unwrap_err();

    assert_eq!(timeout_kind(error), Some(TimeoutKind::Attempt));
}

#[tokio::test(start_paused = true)]
async fn a_slow_call_fails_with_the_total_timeout() {
    let dependency = FakeDependency::new().then(Duration::from_secs(31), Ok("Ada"));

    let error = pipeline(Some(30_000), None)
        .execute(async |_attempt| dependency.call().await)
        .await
        .unwrap_err();

    assert_eq!(timeout_kind(error), Some(TimeoutKind::Total));
}

#[tokio::test(start_paused = true)]
async fn with_both_timeouts_off_a_call_runs_as_long_as_it_takes() {
    let dependency = FakeDependency::new().then(Duration::from_secs(3_600), Ok("Ada"));

    let value = pipeline(None, None)
        .execute(async |_attempt| dependency.call().await)
        .await
        .unwrap();

    assert_eq!(value, "Ada");
}

#[tokio::test(start_paused = true)]
async fn the_attempt_knows_how_long_the_call_has_left() {
    let remaining = Cell::new(None);

    pipeline(Some(30_000), Some(8_000))
        .execute(async |attempt| {
            tokio::time::sleep(Duration::from_secs(5)).await;
            remaining.set(attempt.remaining());
            Ok("Ada")
        })
        .await
        .unwrap();

    assert_eq!(remaining.get(), Some(Duration::from_secs(25)));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_can_run_on_another_task() {
    let users = pipeline(Some(30_000), Some(8_000));
    let dependency = FakeDependency::new().then(Duration::ZERO, Ok("Ada"));

    let value = tokio::spawn(async move {
        users
            .execute(async |_attempt| dependency.call().await)
            .await
    })
    .await
    .unwrap()
    .unwrap();

    assert_eq!(value, "Ada");
}
