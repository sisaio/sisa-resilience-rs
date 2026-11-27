//! Resilience for Rust services. Build a [`Pipeline`] once per dependency when the service starts,
//! clone it wherever that dependency is called, and run each call through it. A [`Classify`]
//! decides what a result means, so a pipeline handles an HTTP 503 as well as an `Err`.
//!
//! ```
//! # #[tokio::main(flavor = "current_thread")]
//! # async fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use sisa_resilience::{Outcome, Pipeline, PipelineSettings};
//!
//! let classify = |result: &Result<u16, std::io::Error>| match result {
//!     Ok(500..) | Err(_) => Outcome::transient(None),
//!     Ok(_) => Outcome::Success,
//! };
//!
//! // A call may take 30 seconds in all and one attempt 8, with up to 3 attempts, by default.
//! let payments = Pipeline::new("payments-api", classify)?.with_settings(PipelineSettings::default())?;
//!
//! let status = payments.execute(async |_attempt| Ok(200)).await?;
//!
//! assert_eq!(status, 200);
//! # Ok(())
//! # }
//! ```

pub use sisa_resilience_core::{
    Attempt, BulkheadSettings, CircuitBreakerSettings, Classify, Jitter, Outcome, Pipeline,
    PipelineSettings, ResilienceError, RetrySettings, SettingsError, TimeoutKind, settings,
};
