//! A tower service behind a pipeline, as a client built from layers would use it.
//!
//! ```sh
//! cargo run -p quickstart --bin tower
//! ```

use std::time::Duration;

use quickstart::{FlakyDependency, classify};
use sisa_resilience::{Pipeline, PipelineSettings, tower::PipelineLayer};
use tower::{ServiceBuilder, ServiceExt, service_fn};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut settings = PipelineSettings::default();
    settings.attempt_timeout_ms = Some(500);
    let payments = Pipeline::new("payments-api", classify)?.with_settings(settings)?;

    // A service that takes a payment id and calls the dependency for it.
    let dependency = FlakyDependency::new(1, Duration::from_millis(50));
    let client = service_fn(move |id: u32| {
        let dependency = dependency.clone();
        async move {
            println!("   calling the dependency for payment {id}");
            dependency.call().await
        }
    });

    // The layer goes where any tower middleware would.
    let service = ServiceBuilder::new()
        .layer(PipelineLayer::new(payments))
        .service(client);

    println!("The first call answers 503, so the layer sends the same request again:");
    let status = service.oneshot(42).await?;
    println!("   returned {status}");

    Ok(())
}
