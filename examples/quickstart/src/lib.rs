//! A dependency that fails on cue, shared by the examples.

use std::{
    fmt,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::Duration,
};

use sisa_resilience::Outcome;

/// What the dependency answers: an HTTP status.
pub type Status = u16;

/// Why a call to the dependency failed before it answered.
#[derive(Debug)]
pub struct Unreachable;

// A message for the examples' output.
impl fmt::Display for Unreachable {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("connection refused")
    }
}

impl std::error::Error for Unreachable {}

/// What a result means: a 5xx or a refused connection may pass, a 4xx won't.
pub fn classify(result: &Result<Status, Unreachable>) -> Outcome {
    match result {
        Ok(500..) | Err(_) => Outcome::transient(None),
        Ok(400..) => Outcome::Permanent,
        Ok(_) => Outcome::Success,
    }
}

/// A dependency that answers 503 to its first `flaky_calls` calls and 200 after, or refuses every
/// call while it is down. Each call takes `latency`. Clones share its state.
#[derive(Debug, Clone)]
pub struct FlakyDependency {
    calls: Arc<AtomicU32>,
    flaky_calls: u32,
    down: Arc<AtomicBool>,
    latency: Duration,
}

impl FlakyDependency {
    /// A dependency that is up, after `flaky_calls` calls answered 503.
    pub fn new(flaky_calls: u32, latency: Duration) -> Self {
        Self {
            calls: Arc::new(AtomicU32::new(0)),
            flaky_calls,
            down: Arc::new(AtomicBool::new(false)),
            latency,
        }
    }

    /// Takes the dependency down, or brings it back up.
    pub fn set_down(&self, down: bool) {
        self.down.store(down, Ordering::SeqCst);
    }

    /// How many calls reached the dependency.
    pub fn calls(&self) -> u32 {
        self.calls.load(Ordering::SeqCst)
    }

    /// One call, as a client would make it.
    pub async fn call(&self) -> Result<Status, Unreachable> {
        let number = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        tokio::time::sleep(self.latency).await;

        if self.down.load(Ordering::SeqCst) {
            Err(Unreachable)
        } else if number <= self.flaky_calls {
            Ok(503)
        } else {
            Ok(200)
        }
    }
}
