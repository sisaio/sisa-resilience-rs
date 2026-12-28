//! Pipelines run end to end, on paused Tokio time.

mod breaker;
mod bulkhead;
mod retry;
mod timeouts;

/// Poll once without allowing paused time to advance.
async fn assert_pending<F: Future>(mut future: std::pin::Pin<&mut F>) {
    std::future::poll_fn(|context| {
        assert!(future.as_mut().poll(context).is_pending());
        std::task::Poll::Ready(())
    })
    .await;
}
