use std::time::Duration;

use sisa_resilience_core::{
    CircuitBreakerSettings, Classify, Jitter, Outcome, Pipeline, PipelineSettings, ResilienceError,
    TimeoutKind,
};
use sisa_resilience_testing::FakeDependency;
use sisa_resilience_tower::PipelineLayer;
use tower::{Layer, ServiceExt, service_fn};

fn classify(result: &Result<String, &'static str>) -> Outcome {
    match result {
        Ok(_) => Outcome::Success,
        Err("busy") => Outcome::transient(None),
        Err(_) => Outcome::Permanent,
    }
}

fn layer(settings: PipelineSettings) -> PipelineLayer<impl Classify<String, &'static str>> {
    let pipeline = Pipeline::new("users-api", classify)
        .and_then(|pipeline| pipeline.with_settings(settings))
        .expect("the test's settings are valid");
    PipelineLayer::new(pipeline)
}

/// A service that greets the name it gets, after the dependency answers.
fn greeter(
    dependency: FakeDependency<(), &'static str>,
) -> impl tower::Service<
    String,
    Response = String,
    Error = &'static str,
    Future = impl Future<Output = Result<String, &'static str>> + Send,
> + Clone
+ Send
+ 'static {
    service_fn(move |name: String| {
        let dependency = dependency.clone();
        async move {
            dependency.call().await?;
            Ok(format!("Hello, {name}"))
        }
    })
}

#[tokio::test(start_paused = true)]
async fn a_request_runs_through_the_inner_service() {
    let dependency = FakeDependency::new().then(Duration::ZERO, Ok(()));
    let service = layer(PipelineSettings::default()).layer(greeter(dependency));

    let greeting = service.oneshot("Ada".to_string()).await.unwrap();

    assert_eq!(greeting, "Hello, Ada");
}

#[tokio::test(start_paused = true)]
async fn a_transient_failure_is_retried_with_the_same_request() {
    let dependency = FakeDependency::new()
        .then(Duration::ZERO, Err("busy"))
        .then(Duration::ZERO, Ok(()));
    let mut settings = PipelineSettings::default();
    if let Some(retry) = settings.retry.as_mut() {
        retry.jitter = Jitter::None;
    }
    let service = layer(settings).layer(greeter(dependency.clone()));

    let greeting = service.oneshot("Ada".to_string()).await.unwrap();

    assert_eq!(greeting, "Hello, Ada");
    assert_eq!(dependency.calls(), 2);
}

#[tokio::test(start_paused = true)]
async fn the_inner_services_error_comes_back_as_inner() {
    let dependency = FakeDependency::new().then(Duration::ZERO, Err("not found"));
    let service = layer(PipelineSettings::default()).layer(greeter(dependency));

    let error = service.oneshot("Ada".to_string()).await.unwrap_err();

    assert_eq!(error.into_inner(), Some("not found"));
}

#[tokio::test(start_paused = true)]
async fn a_slow_inner_service_hits_the_attempt_timeout() {
    let dependency = FakeDependency::new().then(Duration::from_secs(5), Ok(()));
    let mut settings = PipelineSettings::default();
    settings.attempt_timeout_ms = Some(1_000);
    settings.retry = None;
    let service = layer(settings).layer(greeter(dependency));

    let error = service.oneshot("Ada".to_string()).await.unwrap_err();

    assert!(matches!(
        error,
        ResilienceError::Timeout {
            kind: TimeoutKind::Attempt,
            ..
        }
    ));
}

#[tokio::test(start_paused = true)]
async fn services_from_one_layer_share_the_circuit() {
    let mut breaker = CircuitBreakerSettings::default();
    breaker.min_attempts = 1;
    let mut settings = PipelineSettings::default();
    settings.retry = None;
    settings.circuit_breaker = Some(breaker);
    let layer = layer(settings);
    let dependency = FakeDependency::new().then(Duration::ZERO, Err("busy"));
    let first = layer.layer(greeter(dependency.clone()));
    let second = layer.layer(greeter(dependency.clone()));
    let _failed = first.oneshot("Ada".to_string()).await;

    let rejected = second.oneshot("Grace".to_string()).await;

    assert!(matches!(rejected, Err(ResilienceError::CircuitOpen)));
    assert_eq!(dependency.calls(), 1);
}
