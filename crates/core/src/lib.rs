//! The core of Sisa Resilience: the [`Pipeline`] every call to a dependency goes through, its
//! [`PipelineSettings`], the [`Classify`] trait that says what a result means, and the errors.
//! Applications use it through the `sisa-resilience` crate.

mod attempt;
mod breaker;
mod bulkhead;
mod classify;
mod error;
pub mod metrics;
mod pipeline;
mod retry;
pub mod settings;

pub use attempt::Attempt;
pub use classify::{Classify, Outcome};
pub use error::{ResilienceError, SettingsError, TimeoutKind};
pub use pipeline::Pipeline;
pub use settings::{
    BulkheadSettings, CircuitBreakerSettings, Jitter, PipelineSettings, RetrySettings,
};
