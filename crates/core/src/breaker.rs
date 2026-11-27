//! The circuit breaker: it counts attempts in a rolling window, stops letting them through while
//! too many fail, and lets one through as a probe after a break.

use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use opentelemetry::KeyValue;
use tokio::time::Instant;

use crate::{
    metrics::{BreakerState, METRICS},
    settings::CircuitBreakerSettings,
};

/// The window is kept in this many buckets, so an attempt leaves it within a tenth of
/// `window_ms` of its age reaching it, and memory stays fixed however many attempts it sees.
const BUCKETS: usize = 10;

/// The attempts that ended in one bucket's stretch of time.
#[derive(Debug, Default, Clone, Copy)]
struct Bucket {
    /// Which stretch of time, counted from the window's start, the counts are for.
    slot: u128,
    attempts: u32,
    failures: u32,
}

/// The attempts of the last `window_ms`, in [`BUCKETS`] buckets that time reuses in turn.
#[derive(Debug)]
struct Window {
    started: Instant,
    bucket_nanos: u128,
    buckets: [Bucket; BUCKETS],
}

impl Window {
    /// An empty window `length` long.
    fn new(length: Duration) -> Self {
        Self {
            started: Instant::now(),
            bucket_nanos: (length.as_nanos() / BUCKETS as u128).max(1),
            buckets: [Bucket::default(); BUCKETS],
        }
    }

    /// The stretch of time `now` falls in.
    fn slot(&self, now: Instant) -> u128 {
        now.saturating_duration_since(self.started).as_nanos() / self.bucket_nanos
    }

    /// Counts one attempt that ended at `now`, and whether it failed.
    fn record(&mut self, now: Instant, failed: bool) {
        let slot = self.slot(now);
        let bucket = &mut self.buckets[(slot % BUCKETS as u128) as usize];
        if bucket.slot != slot {
            *bucket = Bucket {
                slot,
                ..Bucket::default()
            };
        }

        bucket.attempts = bucket.attempts.saturating_add(1);
        if failed {
            bucket.failures = bucket.failures.saturating_add(1);
        }
    }

    /// The attempts and failures in the window that ends at `now`.
    fn counts(&self, now: Instant) -> (u32, u32) {
        let current = self.slot(now);
        let oldest = current.saturating_sub(BUCKETS as u128 - 1);

        self.buckets
            .iter()
            .filter(|bucket| (oldest..=current).contains(&bucket.slot))
            .fold((0_u32, 0_u32), |(attempts, failures), bucket| {
                (
                    attempts.saturating_add(bucket.attempts),
                    failures.saturating_add(bucket.failures),
                )
            })
    }
}

/// Where the circuit stands.
#[derive(Debug)]
enum State {
    /// Attempts run, and count in the window, boxed since it is far larger than the others.
    Closed(Box<Window>),
    /// Attempts are rejected until `until`.
    Open { until: Instant },
    /// One attempt runs as a probe; `probing` says whether one is running now.
    HalfOpen { probing: bool },
}

/// A pipeline's circuit breaker, shared by its clones.
#[derive(Debug)]
pub(crate) struct CircuitBreaker {
    settings: CircuitBreakerSettings,
    state: Mutex<State>,
    pipeline: Arc<str>,
    attribute: KeyValue,
}

impl CircuitBreaker {
    /// A closed breaker for the pipeline `pipeline`, whose metrics carry `attribute`.
    pub(crate) fn new(
        settings: CircuitBreakerSettings,
        pipeline: Arc<str>,
        attribute: KeyValue,
    ) -> Self {
        METRICS.breaker_changed(&attribute, BreakerState::Closed);

        Self {
            state: Mutex::new(State::Closed(Box::new(Window::new(settings.window())))),
            settings,
            pipeline,
            attribute,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Moves the circuit to `next`, logging and counting the change.
    fn change(&self, state: &mut State, next: State) {
        let (gauge, message) = match next {
            State::Closed(_) => (BreakerState::Closed, "circuit closed"),
            State::Open { .. } => (BreakerState::Open, "circuit opened"),
            State::HalfOpen { .. } => (BreakerState::HalfOpen, "circuit half-open"),
        };

        match gauge {
            BreakerState::HalfOpen => tracing::debug!(pipeline = %self.pipeline, "{message}"),
            _ => tracing::info!(pipeline = %self.pipeline, "{message}"),
        }
        METRICS.breaker_changed(&self.attribute, gauge);
        *state = next;
    }

    /// Lets an attempt through, or `None` when the circuit rejects it: open and still in its
    /// break, or half-open with a probe running. The first attempt after the break is the probe.
    pub(crate) fn enter(&self) -> Option<Permit<'_>> {
        let now = Instant::now();
        let mut state = self.lock();

        let probe = match *state {
            State::Closed(_) => false,
            State::Open { until } if now < until => return None,
            State::HalfOpen { probing: true } => return None,
            State::Open { .. } => {
                self.change(&mut state, State::HalfOpen { probing: true });
                true
            }
            State::HalfOpen { probing: false } => {
                *state = State::HalfOpen { probing: true };
                true
            }
        };

        Some(Permit {
            breaker: self,
            probe,
            recorded: false,
        })
    }

    /// Counts how the attempt that `probe` describes ended.
    fn record(&self, probe: bool, failed: bool) {
        let now = Instant::now();
        let mut state = self.lock();

        let next = match &mut *state {
            State::Closed(window) if !probe => {
                window.record(now, failed);
                let (attempts, failures) = window.counts(now);
                let tripped = failed
                    && attempts >= self.settings.min_attempts
                    && f64::from(failures) >= self.settings.failure_ratio * f64::from(attempts);
                tripped.then(|| State::Open {
                    until: now + self.settings.break_duration(),
                })
            }
            State::HalfOpen { .. } if probe => Some(if failed {
                State::Open {
                    until: now + self.settings.break_duration(),
                }
            } else {
                State::Closed(Box::new(Window::new(self.settings.window())))
            }),
            // An attempt let through before the circuit last changed says nothing about it now.
            _ => None,
        };

        if let Some(next) = next {
            self.change(&mut state, next);
        }
    }
}

/// An attempt the breaker let through. Record how it ended; one dropped unrecorded, such as by
/// the total timeout, counts as nothing, and a probe's slot goes to the next attempt.
#[derive(Debug)]
pub(crate) struct Permit<'breaker> {
    breaker: &'breaker CircuitBreaker,
    probe: bool,
    recorded: bool,
}

impl Permit<'_> {
    /// Counts the attempt, and whether it failed.
    pub(crate) fn record(mut self, failed: bool) {
        self.recorded = true;
        self.breaker.record(self.probe, failed);
    }
}

// Frees the probe's slot when its attempt never finished.
impl Drop for Permit<'_> {
    fn drop(&mut self) {
        if self.recorded || !self.probe {
            return;
        }
        if let State::HalfOpen { probing } = &mut *self.breaker.lock() {
            *probing = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn breaker() -> CircuitBreaker {
        let settings = CircuitBreakerSettings {
            failure_ratio: 0.5,
            min_attempts: 4,
            window_ms: 10_000,
            break_ms: 5_000,
        };
        CircuitBreaker::new(settings, "app".into(), KeyValue::new("pipeline", "app"))
    }

    fn run(breaker: &CircuitBreaker, failed: bool) {
        breaker
            .enter()
            .expect("the circuit lets the attempt through")
            .record(failed);
    }

    #[tokio::test(start_paused = true)]
    async fn the_circuit_stays_closed_under_min_attempts() {
        let breaker = breaker();

        (0..3).for_each(|_| run(&breaker, true));

        assert!(breaker.enter().is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn the_circuit_opens_at_the_failure_ratio() {
        let breaker = breaker();

        run(&breaker, false);
        run(&breaker, true);
        run(&breaker, false);
        run(&breaker, true);

        assert!(breaker.enter().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn the_circuit_stays_closed_under_the_failure_ratio() {
        let breaker = breaker();

        (0..3).for_each(|_| run(&breaker, false));
        run(&breaker, true);

        assert!(breaker.enter().is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn failures_older_than_the_window_are_forgotten() {
        let breaker = breaker();
        (0..3).for_each(|_| run(&breaker, true));

        tokio::time::advance(Duration::from_secs(11)).await;
        run(&breaker, true);

        assert!(breaker.enter().is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn after_the_break_one_probe_runs_at_a_time() {
        let breaker = breaker();
        (0..4).for_each(|_| run(&breaker, true));

        tokio::time::advance(Duration::from_secs(5)).await;
        let probe = breaker.enter();

        assert!(probe.is_some());
        assert!(breaker.enter().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn a_successful_probe_closes_the_circuit() {
        let breaker = breaker();
        (0..4).for_each(|_| run(&breaker, true));
        tokio::time::advance(Duration::from_secs(5)).await;

        run(&breaker, false);

        assert!(breaker.enter().is_some());
        assert!(breaker.enter().is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_probe_opens_the_circuit_again() {
        let breaker = breaker();
        (0..4).for_each(|_| run(&breaker, true));
        tokio::time::advance(Duration::from_secs(5)).await;

        run(&breaker, true);

        assert!(breaker.enter().is_none());
        tokio::time::advance(Duration::from_secs(5)).await;
        assert!(breaker.enter().is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn a_dropped_probe_frees_its_slot() {
        let breaker = breaker();
        (0..4).for_each(|_| run(&breaker, true));
        tokio::time::advance(Duration::from_secs(5)).await;

        drop(breaker.enter());

        assert!(breaker.enter().is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn an_attempt_from_before_the_circuit_opened_does_not_close_it() {
        let breaker = breaker();
        let early = breaker.enter().unwrap();
        (0..4).for_each(|_| run(&breaker, true));
        tokio::time::advance(Duration::from_secs(5)).await;
        let probe = breaker.enter().unwrap();

        early.record(false);

        assert!(breaker.enter().is_none());
        drop(probe);
    }
}
