//! Test helpers shared by the Sisa Resilience crates. Not published.

mod metrics;

pub use metrics::Metrics;

use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};

/// One scripted answer: how long the call takes, and what it returns.
#[derive(Debug)]
struct Answer<T, E> {
    delay: Duration,
    result: Result<T, E>,
}

/// A dependency that answers each call with the next answer in its script, after that answer's
/// delay, and counts the calls. Clones share the script and the count. Run tests on paused Tokio
/// time, so delays pass at once.
#[derive(Debug)]
pub struct FakeDependency<T, E> {
    script: Arc<Mutex<VecDeque<Answer<T, E>>>>,
    calls: Arc<AtomicU32>,
}

impl<T, E> FakeDependency<T, E> {
    /// A dependency with an empty script.
    pub fn new() -> Self {
        Self {
            script: Arc::new(Mutex::new(VecDeque::new())),
            calls: Arc::new(AtomicU32::new(0)),
        }
    }

    /// The dependency with one more answer: `result` after `delay`.
    pub fn then(self, delay: Duration, result: Result<T, E>) -> Self {
        self.script
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(Answer { delay, result });
        self
    }

    /// Answers with the next answer in the script.
    ///
    /// # Panics
    ///
    /// When the script has no answer left, so a test that calls more often than it planned fails.
    pub async fn call(&self) -> Result<T, E> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let answer = self
            .script
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_front()
            .expect("the script has an answer for every call the test makes");

        tokio::time::sleep(answer.delay).await;
        answer.result
    }

    /// How many calls the dependency took.
    pub fn calls(&self) -> u32 {
        self.calls.load(Ordering::SeqCst)
    }
}

// Shares the script and the count, for a test that hands one clone to the operation.
impl<T, E> Clone for FakeDependency<T, E> {
    fn clone(&self) -> Self {
        Self {
            script: Arc::clone(&self.script),
            calls: Arc::clone(&self.calls),
        }
    }
}

// An empty script.
impl<T, E> Default for FakeDependency<T, E> {
    fn default() -> Self {
        Self::new()
    }
}
