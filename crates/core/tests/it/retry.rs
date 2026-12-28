use std::{cell::Cell, time::Duration};

use sisa_resilience_core::{
    Classify, Jitter, Outcome, Pipeline, PipelineSettings, ResilienceError, RetrySettings,
    TimeoutKind,
};
use sisa_resilience_testing::FakeDependency;
use tokio::time::Instant;

/// `"busy"` is transient, `"busy for 2s"` asks for a 2 s wait, and any other error is permanent.
fn classify(result: &Result<&'static str, &'static str>) -> Outcome {
    match result {
        Ok(_) => Outcome::Success,
        Err("busy") => Outcome::transient(None),
        Err("busy for 2s") => Outcome::transient(Duration::from_secs(2)),
        Err(_) => Outcome::Permanent,
    }
}

/// Retry settings that wait exactly 100 ms, then 200 ms, and so on.
fn exact_retry() -> RetrySettings {
    let mut retry = RetrySettings::default();
    retry.jitter = Jitter::None;
    retry
}

fn pipeline(settings: PipelineSettings) -> Pipeline<impl Classify<&'static str, &'static str>> {
    Pipeline::new("users-api", classify)
        .and_then(|pipeline| pipeline.with_settings(settings))
        .expect("the test's settings are valid")
}

fn retrying(retry: RetrySettings) -> Pipeline<impl Classify<&'static str, &'static str>> {
    let mut settings = PipelineSettings::default();
    settings.retry = Some(retry);
    pipeline(settings)
}

#[tokio::test(start_paused = true)]
async fn a_transient_failure_is_retried_until_it_succeeds() {
    let dependency = FakeDependency::new()
        .then(Duration::ZERO, Err("busy"))
        .then(Duration::ZERO, Err("busy"))
        .then(Duration::ZERO, Ok("Ada"));

    let value = retrying(exact_retry())
        .execute(async |_attempt| dependency.call().await)
        .await
        .unwrap();

    assert_eq!(value, "Ada");
    assert_eq!(dependency.calls(), 3);
}

#[tokio::test(start_paused = true)]
async fn a_permanent_failure_is_not_retried() {
    let dependency = FakeDependency::new().then(Duration::ZERO, Err("not found"));

    let error = retrying(exact_retry())
        .execute(async |_attempt| dependency.call().await)
        .await
        .unwrap_err();

    assert_eq!(error.into_inner(), Some("not found"));
    assert_eq!(dependency.calls(), 1);
}

#[tokio::test(start_paused = true)]
async fn retries_stop_at_max_attempts_with_the_last_error() {
    let dependency = FakeDependency::new()
        .then(Duration::ZERO, Err("busy"))
        .then(Duration::ZERO, Err("busy"))
        .then(Duration::ZERO, Err("busy"));

    let error = retrying(exact_retry())
        .execute(async |_attempt| dependency.call().await)
        .await
        .unwrap_err();

    assert_eq!(error.into_inner(), Some("busy"));
    assert_eq!(dependency.calls(), 3);
}

#[tokio::test(start_paused = true)]
async fn each_attempt_knows_its_number() {
    let dependency = FakeDependency::new()
        .then(Duration::ZERO, Err("busy"))
        .then(Duration::ZERO, Ok("Ada"));

    let last_number = Cell::new(0);

    retrying(exact_retry())
        .execute(async |attempt| {
            last_number.set(attempt.number());
            dependency.call().await
        })
        .await
        .unwrap();

    assert_eq!(last_number.get(), 2);
}

#[tokio::test(start_paused = true)]
async fn the_waits_between_attempts_double() {
    let dependency = FakeDependency::new()
        .then(Duration::ZERO, Err("busy"))
        .then(Duration::ZERO, Err("busy"))
        .then(Duration::ZERO, Ok("Ada"));
    let started = Instant::now();

    retrying(exact_retry())
        .execute(async |_attempt| dependency.call().await)
        .await
        .unwrap();

    assert_eq!(started.elapsed(), Duration::from_millis(100 + 200));
}

#[tokio::test(start_paused = true)]
async fn full_jitter_waits_no_longer_than_the_backoff() {
    let dependency = FakeDependency::new()
        .then(Duration::ZERO, Err("busy"))
        .then(Duration::ZERO, Ok("Ada"));
    let started = Instant::now();

    retrying(RetrySettings::default())
        .execute(async |_attempt| dependency.call().await)
        .await
        .unwrap();

    assert!(started.elapsed() <= Duration::from_millis(100));
}

#[tokio::test(start_paused = true)]
async fn a_retry_waits_at_least_what_the_dependency_asked_for() {
    let dependency = FakeDependency::new()
        .then(Duration::ZERO, Err("busy for 2s"))
        .then(Duration::ZERO, Ok("Ada"));
    let started = Instant::now();

    retrying(exact_retry())
        .execute(async |_attempt| dependency.call().await)
        .await
        .unwrap();

    assert_eq!(started.elapsed(), Duration::from_secs(2));
}

#[tokio::test(start_paused = true)]
async fn no_retry_is_made_when_its_wait_would_reach_the_total_timeout() {
    let mut settings = PipelineSettings::default();
    settings.total_timeout_ms = Some(2_000);
    settings.attempt_timeout_ms = Some(500);
    settings.retry = Some(exact_retry());
    let dependency = FakeDependency::new().then(Duration::ZERO, Err("busy for 2s"));
    let started = Instant::now();

    let error = pipeline(settings)
        .execute(async |_attempt| dependency.call().await)
        .await
        .unwrap_err();

    assert_eq!(error.into_inner(), Some("busy for 2s"));
    assert_eq!(started.elapsed(), Duration::ZERO);
}

#[tokio::test(start_paused = true)]
async fn an_attempt_that_times_out_is_retried() {
    let dependency = FakeDependency::new()
        .then(Duration::from_secs(9), Ok("late"))
        .then(Duration::ZERO, Ok("Ada"));

    let value = retrying(exact_retry())
        .execute(async |_attempt| dependency.call().await)
        .await
        .unwrap();

    assert_eq!(value, "Ada");
}

#[tokio::test(start_paused = true)]
async fn the_last_attempt_timing_out_returns_the_attempt_timeout() {
    let dependency = FakeDependency::new()
        .then(Duration::from_secs(9), Ok("late"))
        .then(Duration::from_secs(9), Ok("late"))
        .then(Duration::from_secs(9), Ok("late"));

    let error = retrying(exact_retry())
        .execute(async |_attempt| dependency.call().await)
        .await
        .unwrap_err();

    assert!(matches!(
        error,
        ResilienceError::Timeout {
            kind: TimeoutKind::Attempt,
            ..
        }
    ));
}

#[tokio::test(start_paused = true)]
async fn clones_share_one_retry_budget() {
    let mut retry = exact_retry();
    retry.max_attempts = 2;
    let users = retrying(retry);
    let failing = FakeDependency::new();
    let failing = (0..26).fold(failing, |script, _| {
        script.then(Duration::ZERO, Err("busy"))
    });

    // A new budget holds 10 retries and each call adds a tenth of one, so the first 11 calls
    // retry and the next 4 find the budget spent.
    for _ in 0..15 {
        let clone = users.clone();
        let _error = clone
            .execute(async |_attempt| failing.call().await)
            .await
            .unwrap_err();
    }

    assert_eq!(failing.calls(), 15 + 11);
}

#[tokio::test(start_paused = true)]
async fn a_late_wakeup_cannot_start_a_retry_after_the_total_deadline() {
    let mut settings = PipelineSettings::default();
    settings.total_timeout_ms = Some(101);
    settings.attempt_timeout_ms = None;
    settings.retry = Some(exact_retry());
    let users = pipeline(settings);
    let mut call = std::pin::pin!(users.execute(async |attempt| {
        assert_eq!(attempt.number(), 1);
        Err("busy")
    }));

    super::assert_pending(call.as_mut()).await;
    tokio::time::advance(Duration::from_millis(102)).await;

    assert!(matches!(
        call.await,
        Err(ResilienceError::Timeout {
            kind: TimeoutKind::Total,
            ..
        })
    ));
}

#[tokio::test(start_paused = true)]
async fn an_unrepresentable_retry_after_returns_the_last_result_with_a_deadline() {
    let users = Pipeline::new("users", |_: &Result<(), &str>| {
        Outcome::transient(Duration::MAX)
    })
    .unwrap();

    let error = users.execute(async |_| Err("busy")).await.unwrap_err();
    assert_eq!(error.into_inner(), Some("busy"));
}

#[tokio::test(start_paused = true)]
async fn a_long_retry_after_without_a_deadline_waits_in_full() {
    let mut settings = PipelineSettings::default();
    settings.total_timeout_ms = None;
    let delay = Duration::from_millis(sisa_resilience_core::settings::MAX_DURATION_MS + 1);
    let users = Pipeline::new("users", move |result: &Result<(), ()>| {
        if result.is_err() {
            Outcome::transient(delay)
        } else {
            Outcome::Success
        }
    })
    .unwrap()
    .with_settings(settings)
    .unwrap();
    let started = Instant::now();
    users
        .execute(async |attempt| {
            if attempt.number() == 1 {
                Err(())
            } else {
                Ok(())
            }
        })
        .await
        .unwrap();
    assert_eq!(started.elapsed(), delay);
}

#[tokio::test(start_paused = true)]
async fn cancelled_backoffs_refund_the_budget_and_release_the_result_before_sleep() {
    let users = Pipeline::new("users", |_: &Result<(), std::sync::Arc<()>>| {
        Outcome::transient(Duration::from_secs(1))
    })
    .unwrap();
    let response = std::sync::Arc::new(());
    // Without a refund the twelfth call cannot afford a retry.
    for _ in 0..12 {
        let mut call = std::pin::pin!(users.execute(async |_| Err(response.clone())));
        super::assert_pending(call.as_mut()).await;
        assert_eq!(std::sync::Arc::strong_count(&response), 1);
    }
}
