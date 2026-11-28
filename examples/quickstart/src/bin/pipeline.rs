//! A pipeline calling a flaky dependency: retries, then the circuit breaker, then the bulkhead.
//!
//! ```sh
//! cargo run -p quickstart --bin pipeline
//! ```

use std::time::Duration;

use quickstart::{FlakyDependency, classify};
use sisa_resilience::{
    BulkheadSettings, CircuitBreakerSettings, Jitter, Pipeline, PipelineSettings,
};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // In a service these come from its config file, under the pipeline's name.
    let mut settings = PipelineSettings::default();
    settings.total_timeout_ms = Some(2_000);
    settings.attempt_timeout_ms = Some(500);
    if let Some(retry) = settings.retry.as_mut() {
        retry.base_delay_ms = 50;
        retry.jitter = Jitter::None;
    }
    let mut breaker = CircuitBreakerSettings::default();
    breaker.min_attempts = 4;
    breaker.break_ms = 1_000;
    settings.circuit_breaker = Some(breaker);
    let mut bulkhead = BulkheadSettings::default();
    bulkhead.max_concurrent = 2;
    settings.bulkhead = Some(bulkhead);

    // One pipeline per dependency, built once and cloned wherever the dependency is called.
    let payments = Pipeline::new("payments-api", classify)?.with_settings(settings)?;
    let dependency = FlakyDependency::new(2, Duration::from_millis(100));

    println!("1. The first two calls answer 503, so the call is retried until it gets a 200.");
    let retried = payments
        .execute(async |attempt| {
            let answer = dependency.call().await;
            println!("   attempt {}: {answer:?}", attempt.number());
            answer
        })
        .await?;
    println!("   returned {retried} after {} calls\n", dependency.calls());

    println!("2. The dependency goes down: failures open the circuit, which then fails fast.");
    dependency.set_down(true);
    for call in 1..=3 {
        let result = payments
            .execute(async |attempt| {
                let answer = dependency.call().await;
                println!("   call {call}, attempt {}: {answer:?}", attempt.number());
                answer
            })
            .await;
        println!("   call {call} returned {result:?}");
    }
    // Three of the four attempts so far failed, past the 50% ratio, so the circuit opened after
    // the first failure and the calls after it never reached the dependency.
    println!(
        "   the dependency saw {} calls in all\n",
        dependency.calls()
    );

    println!("3. After the break, one probe finds it back up, and the circuit closes.");
    dependency.set_down(false);
    tokio::time::sleep(Duration::from_secs(1)).await;
    let probed = payments
        .execute(async |_attempt| dependency.call().await)
        .await?;
    println!("   returned {probed}\n");

    println!("4. Three calls at once with room for two: the bulkhead rejects the third.");
    let (first, second, third) = tokio::join!(
        payments.execute(async |_attempt| dependency.call().await),
        payments.execute(async |_attempt| dependency.call().await),
        payments.execute(async |_attempt| dependency.call().await),
    );
    println!("   {first:?}, {second:?}, {third:?}");

    Ok(())
}
