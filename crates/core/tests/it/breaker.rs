use std::time::Duration;

use sisa_resilience_core::{
    CircuitBreakerSettings, Classify, Outcome, Pipeline, PipelineSettings, ResilienceError,
};
use sisa_resilience_testing::FakeDependency;

/// `"busy"` is transient and any other error permanent.
fn classify(result: &Result<&'static str, &'static str>) -> Outcome {
    match result {
        Ok(_) => Outcome::Success,
        Err("busy") => Outcome::transient(None),
        Err(_) => Outcome::Permanent,
    }
}

/// A pipeline with no retries whose circuit opens after 2 failed attempts of 2, for 5 seconds.
fn pipeline() -> Pipeline<impl Classify<&'static str, &'static str>> {
    let mut breaker = CircuitBreakerSettings::default();
    breaker.min_attempts = 2;
    breaker.break_ms = 5_000;
    let mut settings = PipelineSettings::default();
    settings.attempt_timeout_ms = Some(1_000);
    settings.retry = None;
    settings.circuit_breaker = Some(breaker);

    Pipeline::new("users-api", classify)
        .and_then(|pipeline| pipeline.with_settings(settings))
        .expect("the test's settings are valid")
}

async fn call<C: Classify<&'static str, &'static str>>(
    pipeline: &Pipeline<C>,
    dependency: &FakeDependency<&'static str, &'static str>,
) -> Result<&'static str, ResilienceError<&'static str>> {
    pipeline
        .execute(async |_attempt| dependency.call().await)
        .await
}

#[tokio::test(start_paused = true)]
async fn an_open_circuit_rejects_calls_without_running_them() {
    let pipeline = pipeline();
    let dependency = FakeDependency::new()
        .then(Duration::ZERO, Err("busy"))
        .then(Duration::ZERO, Err("busy"));
    let _first = call(&pipeline, &dependency).await;
    let _second = call(&pipeline, &dependency).await;

    let rejected = call(&pipeline, &dependency).await;

    assert!(matches!(rejected, Err(ResilienceError::CircuitOpen)));
    assert_eq!(dependency.calls(), 2);
}

#[tokio::test(start_paused = true)]
async fn attempt_timeouts_open_the_circuit() {
    let pipeline = pipeline();
    let dependency = FakeDependency::new()
        .then(Duration::from_secs(2), Ok("late"))
        .then(Duration::from_secs(2), Ok("late"));
    let _first = call(&pipeline, &dependency).await;
    let _second = call(&pipeline, &dependency).await;

    let rejected = call(&pipeline, &dependency).await;

    assert!(matches!(rejected, Err(ResilienceError::CircuitOpen)));
}

#[tokio::test(start_paused = true)]
async fn permanent_failures_leave_the_circuit_closed() {
    let pipeline = pipeline();
    let dependency = FakeDependency::new()
        .then(Duration::ZERO, Err("not found"))
        .then(Duration::ZERO, Err("not found"))
        .then(Duration::ZERO, Ok("Ada"));
    let _first = call(&pipeline, &dependency).await;
    let _second = call(&pipeline, &dependency).await;

    let value = call(&pipeline, &dependency).await.unwrap();

    assert_eq!(value, "Ada");
}

#[tokio::test(start_paused = true)]
async fn a_probe_after_the_break_closes_the_circuit() {
    let pipeline = pipeline();
    let dependency = FakeDependency::new()
        .then(Duration::ZERO, Err("busy"))
        .then(Duration::ZERO, Err("busy"))
        .then(Duration::ZERO, Ok("Ada"))
        .then(Duration::ZERO, Ok("Grace"));
    let _first = call(&pipeline, &dependency).await;
    let _second = call(&pipeline, &dependency).await;

    tokio::time::advance(Duration::from_secs(5)).await;
    let probed = call(&pipeline, &dependency).await.unwrap();
    let after = call(&pipeline, &dependency).await.unwrap();

    assert_eq!((probed, after), ("Ada", "Grace"));
}

#[tokio::test(start_paused = true)]
async fn a_rejected_attempt_is_not_retried() {
    let mut breaker = CircuitBreakerSettings::default();
    breaker.min_attempts = 1;
    let mut settings = PipelineSettings::default();
    settings.circuit_breaker = Some(breaker);
    let pipeline = Pipeline::new("users-api", classify)
        .unwrap()
        .with_settings(settings)
        .unwrap();
    let dependency = FakeDependency::new().then(Duration::ZERO, Err("busy"));

    let result = call(&pipeline, &dependency).await;

    assert!(matches!(result, Err(ResilienceError::CircuitOpen)));
    assert_eq!(dependency.calls(), 1);
}

#[tokio::test(start_paused = true)]
async fn clones_share_the_circuit() {
    let pipeline = pipeline();
    let clone = pipeline.clone();
    let dependency = FakeDependency::new()
        .then(Duration::ZERO, Err("busy"))
        .then(Duration::ZERO, Err("busy"));
    let _first = call(&pipeline, &dependency).await;
    let _second = call(&pipeline, &dependency).await;

    let rejected = call(&clone, &dependency).await;

    assert!(matches!(rejected, Err(ResilienceError::CircuitOpen)));
}
