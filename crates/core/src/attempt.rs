//! What an operation knows about the attempt it runs.

use std::time::Duration;

use tokio::time::Instant;

/// One attempt at a call: which one it is, and how long the call has left.
#[derive(Debug, Clone, Copy)]
pub struct Attempt {
    number: u32,
    deadline: Option<Instant>,
}

impl Attempt {
    /// The attempt `number` of a call that must end by `deadline`.
    pub(crate) fn new(number: u32, deadline: Option<Instant>) -> Self {
        Self { number, deadline }
    }

    /// Which attempt this is, from 1.
    pub fn number(&self) -> u32 {
        self.number
    }

    /// How long the whole call has left before its total timeout, or `None` with no total timeout.
    /// Pass it on to the dependency, such as in a `grpc-timeout` header, so it stops working on a
    /// call nobody waits for.
    pub fn remaining(&self) -> Option<Duration> {
        self.deadline
            .map(|deadline| deadline.saturating_duration_since(Instant::now()))
    }
}
