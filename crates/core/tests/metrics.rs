//! The timeouts and call durations a pipeline records. A test binary of its own: the instruments
//! are created when the first pipeline is built, from the meter provider installed then, so this
//! test must install its provider before any other test builds a pipeline.

use std::time::Duration;

use opentelemetry::KeyValue;
use sisa_resilience_core::{Outcome, Pipeline, PipelineSettings};
use sisa_resilience_testing::{FakeDependency, Metrics};

fn classify(result: &Result<&'static str, &'static str>) -> Outcome {
    match result {
        Ok(_) => Outcome::Success,
        Err("refused") => Outcome::Permanent,
        Err(_) => Outcome::transient(None),
    }
}

#[tokio::test(start_paused = true)]
async fn a_pipeline_counts_timeouts_and_call_durations() {
    let metrics = Metrics::install();

    let mut settings = PipelineSettings::default();
    settings.total_timeout_ms = Some(1_000);
    settings.attempt_timeout_ms = Some(200);
    let pipeline = Pipeline::new("app", classify)
        .unwrap()
        .with_settings(settings)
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
    let mut short_settings = PipelineSettings::default();
    short_settings.total_timeout_ms = Some(100);
    short_settings.attempt_timeout_ms = None;
    let short = pipeline.clone().with_settings(short_settings).unwrap();
    let slow = FakeDependency::new().then(Duration::from_millis(300), Ok("late"));
    let _result = short.execute(async |_attempt| slow.call().await).await;

    let outcome = |value| [KeyValue::new("outcome", value)];
    let kind = |value| [KeyValue::new("kind", value)];

    assert_eq!(
        metrics.value("sisa.resilience.call.duration", &outcome("success")),
        1
    );
    assert_eq!(
        metrics.value("sisa.resilience.call.duration", &outcome("permanent")),
        1
    );
    assert_eq!(
        metrics.value("sisa.resilience.call.duration", &outcome("transient")),
        1
    );
    assert_eq!(
        metrics.value("sisa.resilience.call.duration", &outcome("timeout")),
        2
    );
    assert_eq!(
        metrics.value("sisa.resilience.timeouts", &kind("attempt")),
        1
    );
    assert_eq!(metrics.value("sisa.resilience.timeouts", &kind("total")), 1);
}
