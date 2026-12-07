//! Bounded sample ring shared between a capture thread and its consumer.
//!
//! The ring keeps latency bounded: when the consumer falls behind, the oldest
//! samples are dropped and counted, so the recording never grows without limit.
//! The count is exposed so the consumer can insert silence for the gap (the
//! "gap fill" behaviour) instead of silently shortening a channel.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Outcome of [`AudioRing::pop`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopResult {
    /// Filled this many samples from the ring.
    Samples(usize),
    /// Nothing arrived before the timeout; call again.
    Timeout,
    /// The producer closed the ring and the buffer is empty.
    Closed,
}

struct RingInner {
    buffer: VecDeque<f32>,
    capacity: usize,
    dropped_samples: u64,
    closed: bool,
    error: Option<String>,
}

/// A bounded, multi-producer/single-consumer ring of `f32` samples.
///
/// Producers call [`push`](Self::push); the consumer calls
/// [`pop`](Self::pop) with a timeout. Cloning is done through [`Arc`] by the
/// caller.
pub struct AudioRing {
    inner: Mutex<RingInner>,
    ready: Condvar,
}

impl AudioRing {
    /// Creates a ring holding at most `capacity_samples` values.
    ///
    /// A zero capacity is clamped to one sample so `push`/`pop` stay well
    /// defined.
    pub fn new(capacity_samples: usize) -> Self {
        Self {
            inner: Mutex::new(RingInner {
                buffer: VecDeque::with_capacity(capacity_samples.max(1)),
                capacity: capacity_samples.max(1),
                dropped_samples: 0,
                closed: false,
                error: None,
            }),
            ready: Condvar::new(),
        }
    }

    /// Pushes samples, dropping the oldest ones when the ring is full.
    ///
    /// Returns how many samples had to be dropped.
    pub fn push(&self, samples: &[f32]) -> usize {
        if samples.is_empty() {
            return 0;
        }
        let mut inner = self.lock();
        if inner.closed {
            return samples.len();
        }
        let overflow = inner
            .buffer
            .len()
            .saturating_add(samples.len())
            .saturating_sub(inner.capacity);
        let mut dropped = 0;
        for _ in 0..overflow.min(inner.buffer.len()) {
            inner.buffer.pop_front();
            dropped += 1;
        }
        // If the incoming block alone is larger than the ring, keep its tail.
        let skip = overflow.saturating_sub(dropped);
        if skip > 0 {
            dropped += skip;
        }
        inner
            .buffer
            .extend(samples.iter().skip(skip).copied());
        inner.dropped_samples += dropped as u64;
        drop(inner);
        self.ready.notify_all();
        dropped
    }

    /// Pops up to `out.len()` samples, waiting at most `timeout`.
    pub fn pop(&self, out: &mut [f32], timeout: Duration) -> PopResult {
        if out.is_empty() {
            return PopResult::Samples(0);
        }
        let deadline = Instant::now() + timeout;
        let mut inner = self.lock();
        loop {
            if !inner.buffer.is_empty() {
                let count = out.len().min(inner.buffer.len());
                for slot in &mut out[..count] {
                    *slot = inner.buffer.pop_front().expect("length checked above");
                }
                return PopResult::Samples(count);
            }
            if inner.closed {
                return PopResult::Closed;
            }
            let now = Instant::now();
            if now >= deadline {
                return PopResult::Timeout;
            }
            let (guard, _) = self
                .ready
                .wait_timeout(inner, deadline - now)
                .expect("ring mutex poisoned");
            inner = guard;
        }
    }

    /// Closes the ring after the buffered samples are drained.
    pub fn close(&self) {
        let mut inner = self.lock();
        inner.closed = true;
        drop(inner);
        self.ready.notify_all();
    }

    /// Closes the ring and reports why the producer stopped. A pending
    /// [`pop`](Self::pop) that finds no samples returns [`PopResult::Closed`]
    /// and the consumer can read the reason with [`error`](Self::error).
    pub fn close_with_error(&self, message: impl Into<String>) {
        let mut inner = self.lock();
        inner.closed = true;
        inner.error = Some(message.into());
        drop(inner);
        self.ready.notify_all();
    }

    /// Records samples the device itself dropped (a WASAPI data
    /// discontinuity), so the consumer can pad the timeline with silence.
    pub fn note_gap(&self, samples: usize) {
        let mut inner = self.lock();
        inner.dropped_samples = inner.dropped_samples.saturating_add(samples as u64);
    }

    /// Samples waiting to be consumed.
    pub fn available(&self) -> usize {
        self.lock().buffer.len()
    }

    /// Total samples dropped because the consumer fell behind.
    pub fn dropped_samples(&self) -> u64 {
        self.lock().dropped_samples
    }

    /// True once the producer closed the ring.
    pub fn is_closed(&self) -> bool {
        self.lock().closed
    }

    /// Why the producer closed the ring, when it reported an error.
    pub fn error(&self) -> Option<String> {
        self.lock().error.clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, RingInner> {
        self.inner.lock().expect("ring mutex poisoned")
    }
}

/// Shared handle to a ring.
pub type SharedRing = Arc<AudioRing>;

#[cfg(test)]
mod tests {
    use super::*;

    fn pop_exact(ring: &AudioRing, count: usize) -> Vec<f32> {
        let mut out = vec![0.0; count];
        match ring.pop(&mut out, Duration::from_millis(50)) {
            PopResult::Samples(n) => {
                out.truncate(n);
                out
            }
            other => panic!("expected samples, got {other:?}"),
        }
    }

    #[test]
    fn preserves_order_across_wraparound() {
        let ring = AudioRing::new(4);
        assert_eq!(ring.push(&[1.0, 2.0, 3.0]), 0);
        assert_eq!(pop_exact(&ring, 2), vec![1.0, 2.0]);
        assert_eq!(ring.push(&[4.0, 5.0, 6.0]), 0);
        assert_eq!(pop_exact(&ring, 4), vec![3.0, 4.0, 5.0, 6.0]);
    }

    #[test]
    fn overflow_drops_oldest_and_counts() {
        let ring = AudioRing::new(4);
        assert_eq!(ring.push(&[1.0, 2.0, 3.0, 4.0]), 0);
        assert_eq!(ring.push(&[5.0, 6.0]), 2);
        assert_eq!(ring.dropped_samples(), 2);
        assert_eq!(pop_exact(&ring, 4), vec![3.0, 4.0, 5.0, 6.0]);
    }

    #[test]
    fn block_larger_than_capacity_keeps_tail() {
        let ring = AudioRing::new(2);
        assert_eq!(ring.push(&[1.0, 2.0, 3.0, 4.0, 5.0]), 3);
        assert_eq!(ring.dropped_samples(), 3);
        assert_eq!(pop_exact(&ring, 2), vec![4.0, 5.0]);
    }

    #[test]
    fn pop_times_out_on_empty_ring() {
        let ring = AudioRing::new(8);
        let mut out = [0.0; 4];
        let started = Instant::now();
        assert_eq!(
            ring.pop(&mut out, Duration::from_millis(20)),
            PopResult::Timeout
        );
        assert!(started.elapsed() >= Duration::from_millis(15));
    }

    #[test]
    fn close_wakes_a_waiting_consumer() {
        let ring = Arc::new(AudioRing::new(8));
        let waiter = {
            let ring = Arc::clone(&ring);
            std::thread::spawn(move || {
                let mut out = [0.0; 4];
                ring.pop(&mut out, Duration::from_secs(5))
            })
        };
        std::thread::sleep(Duration::from_millis(20));
        ring.close_with_error("device unplugged");
        assert_eq!(waiter.join().unwrap(), PopResult::Closed);
        assert_eq!(ring.error().as_deref(), Some("device unplugged"));
    }

    #[test]
    fn buffered_samples_survive_close() {
        let ring = AudioRing::new(8);
        ring.push(&[1.0, 2.0]);
        ring.close();
        assert_eq!(pop_exact(&ring, 4), vec![1.0, 2.0]);
        let mut out = [0.0; 4];
        assert_eq!(
            ring.pop(&mut out, Duration::from_millis(1)),
            PopResult::Closed
        );
    }

    #[test]
    fn push_after_close_is_dropped() {
        let ring = AudioRing::new(8);
        ring.close();
        assert_eq!(ring.push(&[1.0, 2.0]), 2);
        assert_eq!(ring.available(), 0);
    }
}
