//! Runs each request of a [tower](https://docs.rs/tower) service through a Sisa Resilience
//! [`Pipeline`], so clients built from layers, such as hyper's and tonic's, get its timeouts,
//! retries, circuit breaker and bulkhead. Applications use it through the `sisa-resilience`
//! crate's `tower` feature.
//!
//! ```
//! # #[tokio::main(flavor = "current_thread")]
//! # async fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use sisa_resilience_core::{Outcome, Pipeline};
//! use sisa_resilience_tower::PipelineLayer;
//! use tower::{ServiceBuilder, ServiceExt, service_fn};
//!
//! let classify = |result: &Result<u16, std::io::Error>| match result {
//!     Ok(500..) | Err(_) => Outcome::transient(None),
//!     Ok(_) => Outcome::Success,
//! };
//! let pipeline = Pipeline::new("users-api", classify)?;
//!
//! let users = ServiceBuilder::new()
//!     .layer(PipelineLayer::new(pipeline))
//!     .service(service_fn(async |_id: u32| Ok::<_, std::io::Error>(200)));
//!
//! assert_eq!(users.oneshot(7).await?, 200);
//! # Ok(())
//! # }
//! ```

use std::{
    fmt,
    future::{Future, poll_fn},
    pin::Pin,
    task::{Context, Poll},
};

use sisa_resilience_core::{Classify, Pipeline, ResilienceError};
use tower::{Layer, Service};

/// A [`Layer`] that runs every request of the service it wraps through `pipeline`. Clone the
/// pipeline it is built from, or the layer, to share the pipeline's state, such as its circuit
/// breaker, with other callers of the same dependency.
pub struct PipelineLayer<C> {
    pipeline: Pipeline<C>,
}

impl<C> PipelineLayer<C> {
    /// A layer that runs each request through `pipeline`.
    pub fn new(pipeline: Pipeline<C>) -> Self {
        Self { pipeline }
    }
}

// Shares the pipeline; needs no `Clone` on the classifier.
impl<C> Clone for PipelineLayer<C> {
    fn clone(&self) -> Self {
        Self {
            pipeline: self.pipeline.clone(),
        }
    }
}

// The pipeline's name and settings.
impl<C> fmt::Debug for PipelineLayer<C> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PipelineLayer")
            .field("pipeline", &self.pipeline)
            .finish()
    }
}

// Wraps a service in a `PipelineService` over a clone of the pipeline.
impl<S, C> Layer<S> for PipelineLayer<C> {
    type Service = PipelineService<S, C>;

    fn layer(&self, inner: S) -> Self::Service {
        PipelineService {
            inner,
            pipeline: self.pipeline.clone(),
        }
    }
}

/// A [`Service`] that runs each request of `inner` through a pipeline, as
/// [`Pipeline::execute`] runs an operation. Each attempt calls a clone of `inner` with a clone of
/// the request, once that clone is ready, so its wait for readiness counts against the attempt
/// timeout.
///
/// It is always ready itself: requests wait in the pipeline, and its bulkhead, when it has one,
/// caps them. Its errors are [`ResilienceError`]s over the inner service's.
pub struct PipelineService<S, C> {
    inner: S,
    pipeline: Pipeline<C>,
}

// Clones the inner service, and shares the pipeline.
impl<S: Clone, C> Clone for PipelineService<S, C> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            pipeline: self.pipeline.clone(),
        }
    }
}

// The pipeline's name and settings; the inner service may have no `Debug`.
impl<S, C> fmt::Debug for PipelineService<S, C> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PipelineService")
            .field("pipeline", &self.pipeline)
            .finish_non_exhaustive()
    }
}

// Each request runs through the pipeline, each attempt on a ready clone of the inner service.
impl<S, C, Request> Service<Request> for PipelineService<S, C>
where
    S: Service<Request> + Clone + Send + 'static,
    S::Future: Send,
    S::Response: Send,
    S::Error: Send,
    Request: Clone + Send + 'static,
    C: Classify<S::Response, S::Error>,
{
    type Response = S::Response;
    type Error = ResilienceError<S::Error>;
    type Future = Pin<Box<dyn Future<Output = Result<S::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, _context: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: Request) -> Self::Future {
        let pipeline = self.pipeline.clone();
        let inner = self.inner.clone();

        // A plain closure returning an `async move` block: each attempt's future owns its own
        // clones, which an async closure's future would borrow from the closure instead.
        Box::pin(async move {
            pipeline
                .execute(move |_attempt| {
                    let mut service = inner.clone();
                    let request = request.clone();
                    async move {
                        poll_fn(|context| service.poll_ready(context)).await?;
                        service.call(request).await
                    }
                })
                .await
        })
    }
}
