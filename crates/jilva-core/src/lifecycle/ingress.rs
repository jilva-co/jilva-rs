//! Bounded, non-blocking delivery to the application model.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

/// A rejected external message. Both variants return ownership to the producer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrySendError<M> {
    /// Either the message count or the payload byte limit would be exceeded.
    Full(M),
    /// The app was cancelled, shut down or dropped.
    Disconnected(M),
}

struct Queue<M> {
    messages: VecDeque<(M, usize)>,
    bytes: usize,
    closed: bool,
}

impl<M> Queue<M> {
    fn close(shared: &Mutex<Self>) {
        // Never run user destructors under the queue lock.
        let pending = {
            let mut queue = lock(shared);
            queue.closed = true;
            queue.bytes = 0;
            std::mem::take(&mut queue.messages)
        };
        drop(pending);
    }
}

fn lock<M>(shared: &Mutex<Queue<M>>) -> MutexGuard<'_, Queue<M>> {
    // No user code runs while locked. Recover the queue after an unwind.
    shared
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A cloneable producer for an app's bounded external queue.
///
/// Created by [`App::enable_ingress`](crate::App::enable_ingress). Only the
/// message needs to be `Send` to move this handle to a worker thread.
pub struct Sender<M> {
    shared: Arc<Mutex<Queue<M>>>,
    max_messages: usize,
    max_bytes: usize,
    payload_bytes: fn(&M) -> usize,
}

impl<M> Clone for Sender<M> {
    fn clone(&self) -> Self {
        Self {
            shared: Arc::clone(&self.shared),
            max_messages: self.max_messages,
            max_bytes: self.max_bytes,
            payload_bytes: self.payload_bytes,
        }
    }
}

impl<M> Sender<M> {
    /// Attempts to enqueue one message without waiting for capacity.
    /// Accepted messages are ordered by insertion across all producers.
    ///
    /// # Errors
    ///
    /// Returns [`TrySendError::Full`] when either limit would be exceeded or
    /// [`TrySendError::Disconnected`] after shutdown. Retry a full message
    /// before sending later chunks if their order matters.
    pub fn try_send(&self, message: M) -> Result<(), TrySendError<M>> {
        let bytes = (self.payload_bytes)(&message);
        let mut queue = lock(&self.shared);
        if queue.closed {
            return Err(TrySendError::Disconnected(message));
        }
        if queue.messages.len() >= self.max_messages || bytes > self.max_bytes - queue.bytes {
            return Err(TrySendError::Full(message));
        }
        queue.bytes += bytes;
        queue.messages.push_back((message, bytes));
        Ok(())
    }

    /// Requests cooperative app shutdown, even when the queue is full.
    /// Immediately disconnects all producers and discards queued messages.
    /// An update already in progress may finish. Repeated calls are harmless.
    pub fn cancel(&self) {
        Queue::close(&self.shared);
    }
}

pub(super) struct Inbox<M>(Arc<Mutex<Queue<M>>>);

impl<M> Inbox<M> {
    pub(super) fn new(
        max_messages: usize,
        max_bytes: usize,
        payload_bytes: fn(&M) -> usize,
    ) -> (Self, Sender<M>) {
        let shared = Arc::new(Mutex::new(Queue {
            messages: VecDeque::new(),
            bytes: 0,
            closed: false,
        }));
        let sender = Sender {
            shared: Arc::clone(&shared),
            max_messages,
            max_bytes,
            payload_bytes,
        };
        (Self(shared), sender)
    }

    pub(super) fn ready(&self) -> bool {
        let queue = lock(&self.0);
        queue.closed || !queue.messages.is_empty()
    }

    pub(super) fn cancelled(&self) -> bool {
        lock(&self.0).closed
    }

    /// Snapshot the turn's budget so a producer cannot extend it indefinitely.
    pub(super) fn batch_len(&self, limit: usize) -> usize {
        lock(&self.0).messages.len().min(limit)
    }

    pub(super) fn pop(&self) -> Option<M> {
        let mut queue = lock(&self.0);
        let (message, bytes) = queue.messages.pop_front()?;
        queue.bytes -= bytes;
        Some(message)
    }
}

impl<M> Drop for Inbox<M> {
    fn drop(&mut self) {
        Queue::close(&self.0);
    }
}
