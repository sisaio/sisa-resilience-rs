//! The bulkhead: a cap on a pipeline's attempts in flight, with a bounded queue for the rest.

use std::sync::atomic::{AtomicU32, Ordering};

use tokio::sync::{Semaphore, SemaphorePermit};

use crate::settings::BulkheadSettings;

/// A place in the queue, given back when the attempt holding it gets a slot or is dropped.
struct QueuePlace<'bulkhead>(&'bulkhead AtomicU32);

// Gives the place back however the wait ends, a timeout included.
impl Drop for QueuePlace<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// A pipeline's bulkhead, shared by its clones: `max_concurrent` slots, and room for
/// `max_queued` attempts to wait for one.
#[derive(Debug)]
pub(crate) struct Bulkhead {
    slots: Semaphore,
    queued: AtomicU32,
    max_queued: u32,
}

impl Bulkhead {
    /// A bulkhead with every slot free and an empty queue.
    pub(crate) fn new(settings: &BulkheadSettings) -> Self {
        Self {
            slots: Semaphore::new(settings.max_concurrent as usize),
            queued: AtomicU32::new(0),
            max_queued: settings.max_queued,
        }
    }

    /// A slot for one attempt, held until the slot is dropped. Waits in the queue when every slot
    /// is taken; `None` at once when the queue is full too.
    pub(crate) async fn enter(&self) -> Option<SemaphorePermit<'_>> {
        if let Ok(slot) = self.slots.try_acquire() {
            return Some(slot);
        }

        let reserved = self.queued.fetch_add(1, Ordering::Relaxed);
        let _place = QueuePlace(&self.queued);
        if reserved >= self.max_queued {
            return None;
        }

        // Fails only on a closed semaphore, and this one is never closed.
        self.slots.acquire().await.ok()
    }
}

#[cfg(test)]
mod tests {
    use std::{future::Future, pin::pin, task::Poll};

    use super::*;

    fn bulkhead(max_concurrent: u32, max_queued: u32) -> Bulkhead {
        Bulkhead::new(&BulkheadSettings {
            max_concurrent,
            max_queued,
        })
    }

    /// Whether `future` finishes on its first poll.
    async fn ready_now(future: impl Future) -> bool {
        let mut future = pin!(future);
        std::future::poll_fn(|context| Poll::Ready(future.as_mut().poll(context).is_ready())).await
    }

    #[tokio::test]
    async fn attempts_up_to_max_concurrent_get_a_slot() {
        let bulkhead = bulkhead(2, 0);

        let first = bulkhead.enter().await;
        let second = bulkhead.enter().await;

        assert!(first.is_some() && second.is_some());
        assert!(bulkhead.enter().await.is_none());
    }

    #[tokio::test]
    async fn a_freed_slot_goes_to_the_next_attempt() {
        let bulkhead = bulkhead(1, 0);
        drop(bulkhead.enter().await);

        assert!(bulkhead.enter().await.is_some());
    }

    #[tokio::test]
    async fn an_attempt_waits_in_the_queue_while_it_has_room() {
        let bulkhead = bulkhead(1, 1);
        let _slot = bulkhead.enter().await;

        let waiting = ready_now(bulkhead.enter()).await;

        assert!(!waiting);
        assert_eq!(bulkhead.queued.load(Ordering::Relaxed), 0);
    }

    #[tokio::test]
    async fn a_full_queue_rejects_at_once() {
        let bulkhead = bulkhead(1, 1);
        let _slot = bulkhead.enter().await;
        let mut waiting = pin!(bulkhead.enter());
        assert!(!ready_now(waiting.as_mut()).await);

        assert!(bulkhead.enter().await.is_none());
    }

    #[tokio::test]
    async fn a_queued_attempt_gets_the_slot_once_freed() {
        let bulkhead = bulkhead(1, 1);
        let slot = bulkhead.enter().await;
        let mut waiting = pin!(bulkhead.enter());
        assert!(!ready_now(waiting.as_mut()).await);

        drop(slot);

        assert!(waiting.await.is_some());
    }
}
