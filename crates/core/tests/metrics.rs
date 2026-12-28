//! The retries, timeouts and call durations a pipeline records. A test binary of its own: the
//! instruments are created when the first pipeline is built, from the meter provider installed
//! then, so this test must install its provider before any other test builds a pipeline.

use std::time::Duration;

use opentelemetry::KeyValue;
use sisa_resilience_core::{
    BulkheadSettings, CircuitBreakerSettings, Jitter, Outcome, Pipeline, PipelineSettings,
    RetrySettings,
};
use sisa_resilience_testing::{FakeDependency, Metrics};

fn classify(result: &Result<&'static str, &'static str>) -> Outcome {
    match result {
        Ok(_) => Outcome::Success,
        Err("refused") => Outcome::Permanent,
        Err(_) => Outcome::transient(None),
    }
}

#[tokio::test(start_paused = true)]
async fn a_pipeline_counts_retries_timeouts_rejections_and_call_durations() {
    let metrics = Metrics::install();

    // One attempt per call: a success, a permanent and a transient failure, an attempt timeout.
    let mut once = PipelineSettings::default();
    once.total_timeout_ms = Some(1_000);
    once.attempt_timeout_ms = Some(200);
    once.retry = None;
    let pipeline = Pipeline::new("app", classify)
        .unwrap()
        .with_settings(once)
        .unwrap();
    let dependency = FakeDependency::new()
        .then(Duration::ZERO, Ok("Ada"))
        .then(Duration::ZERO, Err("refused"))
        .then(Duration::ZERO, Err("reset"))
        .then(Duration::from_millis(300), Ok("late"));

    for _call in 0..4 {
        let _result = pipeline
            .execute(async |_attempt| dependency.call().await)
            .await;
    }

    // A total timeout shorter than the attempt's: the whole call ends first.
    let mut short = PipelineSettings::default();
    short.total_timeout_ms = Some(100);
    short.attempt_timeout_ms = None;
    short.retry = None;
    let slow = FakeDependency::new().then(Duration::from_millis(300), Ok("late"));
    let _timed_out = pipeline
        .clone()
        .with_settings(short)
        .unwrap()
        .execute(async |_attempt| slow.call().await)
        .await;

    // Three attempts, waiting 100 ms then 200 ms: a transient failure, an attempt timeout, and a
    // transient failure with no attempt left.
    let mut retry = RetrySettings::default();
    retry.jitter = Jitter::None;
    let mut retrying = PipelineSettings::default();
    retrying.total_timeout_ms = Some(1_000);
    retrying.attempt_timeout_ms = Some(200);
    retrying.retry = Some(retry);
    // A cancelled backoff never starts a retry and must not increment its counter.
    let cancelled = pipeline.clone().with_settings(retrying.clone()).unwrap();
    tokio::select! {
        biased;
        _ = cancelled.execute(async |_| Err("reset")) => panic!("expected backoff"),
        () = std::future::ready(()) => {}
    }
    let flaky = FakeDependency::new()
        .then(Duration::ZERO, Err("reset"))
        .then(Duration::from_millis(300), Ok("late"))
        .then(Duration::ZERO, Err("reset"));
    let _exhausted = pipeline
        .clone()
        .with_settings(retrying)
        .unwrap()
        .execute(async |_attempt| flaky.call().await)
        .await;

    // A circuit that opens after two transient failures, then rejects the third call.
    let mut breaker = CircuitBreakerSettings::default();
    breaker.min_attempts = 2;
    let mut breaking = PipelineSettings::default();
    breaking.retry = None;
    breaking.circuit_breaker = Some(breaker);
    let breaking = pipeline.clone().with_settings(breaking).unwrap();
    let failing = FakeDependency::new()
        .then(Duration::ZERO, Err("reset"))
        .then(Duration::ZERO, Err("reset"));
    for _call in 0..3 {
        let _result = breaking
            .execute(async |_attempt| failing.call().await)
            .await;
    }

    // A bulkhead of one slot and no queue: of two calls at once, the second is rejected.
    let mut bulkhead = BulkheadSettings::default();
    bulkhead.max_concurrent = 1;
    let mut capped = PipelineSettings::default();
    capped.retry = None;
    capped.bulkhead = Some(bulkhead);
    let capped = pipeline.clone().with_settings(capped).unwrap();
    let busy = FakeDependency::new().then(Duration::from_millis(100), Ok("Ada"));
    let _both = tokio::join!(
        capped.execute(async |_attempt| busy.call().await),
        capped.execute(async |_attempt| busy.call().await),
    );

    let attribute = |key, value| [KeyValue::new(key, value)];

    assert_eq!(
        metrics.value(
            "sisa.resilience.call.duration",
            &attribute("outcome", "success")
        ),
        2
    );
    assert_eq!(
        metrics.value(
            "sisa.resilience.call.duration",
            &attribute("outcome", "permanent")
        ),
        1
    );
    assert_eq!(
        metrics.value(
            "sisa.resilience.call.duration",
            &attribute("outcome", "transient")
        ),
        4
    );
    assert_eq!(
        metrics.value(
            "sisa.resilience.call.duration",
            &attribute("outcome", "rejected")
        ),
        2
    );
    assert_eq!(
        metrics.value(
            "sisa.resilience.rejections",
            &attribute("strategy", "bulkhead")
        ),
        1
    );
    assert_eq!(
        metrics.value(
            "sisa.resilience.rejections",
            &attribute("strategy", "breaker")
        ),
        1
    );
    assert_eq!(metrics.value("sisa.resilience.breaker.state", &[]), 2);
    assert_eq!(
        metrics.value(
            "sisa.resilience.call.duration",
            &attribute("outcome", "timeout")
        ),
        2
    );
    assert_eq!(
        metrics.value("sisa.resilience.timeouts", &attribute("kind", "attempt")),
        2
    );
    assert_eq!(
        metrics.value("sisa.resilience.timeouts", &attribute("kind", "total")),
        1
    );
    assert_eq!(
        metrics.value("sisa.resilience.retries", &attribute("reason", "transient")),
        1
    );
    assert_eq!(
        metrics.value("sisa.resilience.retries", &attribute("reason", "timeout")),
        1
    );
    assert_eq!(
        metrics.value(
            "sisa.resilience.retries.exhausted",
            &attribute("cause", "attempts")
        ),
        1
    );
}
