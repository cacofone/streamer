//! A first-in, first-out buffer between a station and a renderer.
//!
//! Chunks go in at one end and come out at the other in the same order. The size is counted in
//! seconds of audio, not bytes, so a limit of 20 seconds means the same for a quiet stream and
//! for a 192 kHz one. When the buffer is full, `Fifo::push` waits until the other end has
//! taken something: nothing is dropped and nothing is reordered.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::Notify;

use super::tags::TrackInfo;

/// A piece of the stream and the audio it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Chunk {
    /// The bytes to send on.
    pub bytes: Vec<u8>,
    /// How long the audio in the bytes plays; zero for a header.
    pub duration: Duration,
    /// The song that starts with this piece, when it is the first piece of one.
    pub track: Option<Arc<TrackInfo>>,
}

#[derive(Debug, Default)]
struct State {
    queue: VecDeque<Chunk>,
    buffered: Duration,
    closed: bool,
    /// A full buffer drops its oldest chunk instead of making the writer wait (a pause).
    dropping: bool,
}

/// The buffer. Share it with an `Arc`: one task pushes, another pops.
#[derive(Debug, Default)]
pub(crate) struct Fifo {
    state: Mutex<State>,
    /// Signalled when a chunk was added or the buffer was closed.
    data: Notify,
    /// Signalled when a chunk was taken out.
    space: Notify,
}

impl Fifo {
    /// An empty buffer.
    pub(crate) fn new() -> Arc<Fifo> {
        Arc::new(Fifo::default())
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// How much audio is waiting.
    pub(crate) fn buffered(&self) -> Duration {
        self.lock().buffered
    }

    /// Chooses what a full buffer does: drop its oldest chunk (`true`, while paused) or make the
    /// writer wait (`false`).
    pub(crate) fn set_dropping(&self, dropping: bool) {
        self.lock().dropping = dropping;
        // a writer that waited for room can go on
        self.space.notify_waiters();
    }

    /// Whether the buffer was closed: the stream is over.
    pub(crate) fn is_closed(&self) -> bool {
        self.lock().closed
    }

    /// Whether nothing is waiting.
    pub(crate) fn is_empty(&self) -> bool {
        self.lock().queue.is_empty()
    }

    /// Adds a chunk at the end. If the buffer already holds `capacity` of audio, waits until
    /// there is room. A chunk is always accepted into an empty buffer, however long it is.
    /// Returns `false` (and drops the chunk) when the buffer was closed.
    pub(crate) async fn push(&self, chunk: Chunk, capacity: Duration) -> bool {
        loop {
            // registered before the check, so that a signal in between is not lost
            let space = self.space.notified();
            {
                let mut state = self.lock();
                if state.closed {
                    return false;
                }
                if state.buffered < capacity || state.queue.is_empty() {
                    state.buffered += chunk.duration;
                    state.queue.push_back(chunk);
                    drop(state);
                    self.data.notify_waiters();
                    return true;
                }
                if state.dropping {
                    while state.buffered >= capacity {
                        let Some(old) = state.queue.pop_front() else {
                            break;
                        };
                        state.buffered = state.buffered.saturating_sub(old.duration);
                    }
                    state.buffered += chunk.duration;
                    state.queue.push_back(chunk);
                    drop(state);
                    self.data.notify_waiters();
                    return true;
                }
            }
            space.await;
        }
    }

    /// Puts a chunk back at the front, where it was taken from: for a connection that ends
    /// before it sends the chunk, so that the next connection starts with it.
    pub(crate) fn push_front(&self, chunk: Chunk) {
        {
            let mut state = self.lock();
            state.buffered += chunk.duration;
            state.queue.push_front(chunk);
        }
        self.data.notify_waiters();
    }

    /// Throws away everything that is buffered. For a live stream that was paused: what is
    /// buffered is old, and there is nothing to resume it from.
    pub(crate) fn clear(&self) {
        {
            let mut state = self.lock();
            state.queue.clear();
            state.buffered = Duration::ZERO;
        }
        // a writer that was waiting for room has room now
        self.space.notify_waiters();
    }

    /// Takes the oldest chunk, waiting for one if there is none. `None` when the buffer is
    /// closed and empty: the stream is over.
    pub(crate) async fn pop(&self) -> Option<Chunk> {
        loop {
            let data = self.data.notified();
            {
                let mut state = self.lock();
                if let Some(chunk) = state.queue.pop_front() {
                    state.buffered = state.buffered.saturating_sub(chunk.duration);
                    drop(state);
                    self.space.notify_waiters();
                    return Some(chunk);
                }
                if state.closed {
                    return None;
                }
            }
            data.await;
        }
    }

    /// Waits until at least `level` of audio is buffered, or the buffer is closed.
    #[cfg(test)]
    pub(crate) async fn wait_for(&self, level: Duration) {
        loop {
            let data = self.data.notified();
            {
                let state = self.lock();
                if state.buffered >= level || state.closed {
                    return;
                }
            }
            data.await;
        }
    }

    /// Waits until something is added, taken out or the buffer is closed, or for at most 200 ms.
    /// For a reader that checks a condition of its own in a loop.
    pub(crate) async fn wait_for_change(&self) {
        let data = self.data.notified();
        let space = self.space.notified();
        let _ = tokio::time::timeout(Duration::from_millis(200), async {
            tokio::select! { () = data => {}, () = space => {} }
        })
        .await;
    }

    /// Wakes whoever waits in [`wait_for_change`](Self::wait_for_change).
    pub(crate) fn wake(&self) {
        self.data.notify_waiters();
    }

    /// Ends the stream: what is buffered can still be taken out, then `pop` gives `None`.
    pub(crate) fn close(&self) {
        self.lock().closed = true;
        self.data.notify_waiters();
        self.space.notify_waiters();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(tag: u8, seconds: u64) -> Chunk {
        Chunk {
            bytes: vec![tag],
            duration: Duration::from_secs(seconds),
            track: None,
        }
    }

    const CAPACITY: Duration = Duration::from_secs(20);

    #[tokio::test]
    async fn chunks_come_out_in_the_order_they_went_in() {
        let fifo = Fifo::new();
        for tag in 1..=5 {
            assert!(fifo.push(chunk(tag, 1), CAPACITY).await);
        }
        assert_eq!(fifo.buffered(), Duration::from_secs(5));
        for tag in 1..=5 {
            assert_eq!(fifo.pop().await.unwrap().bytes, [tag]);
        }
        assert_eq!(fifo.buffered(), Duration::ZERO);
    }

    #[tokio::test]
    async fn a_full_buffer_makes_the_writer_wait_and_loses_nothing() {
        let fifo = Fifo::new();
        // 10 seconds of room, filled by two chunks of 5
        let room = Duration::from_secs(10);
        fifo.push(chunk(1, 5), room).await;
        fifo.push(chunk(2, 5), room).await;

        let writer = {
            let fifo = Arc::clone(&fifo);
            tokio::spawn(async move { fifo.push(chunk(3, 5), room).await })
        };
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(
            !writer.is_finished(),
            "the writer waits while the buffer is full"
        );
        assert_eq!(fifo.buffered(), Duration::from_secs(10));

        assert_eq!(fifo.pop().await.unwrap().bytes, [1]);
        assert!(
            writer.await.unwrap(),
            "the writer went on once there was room"
        );
        assert_eq!(fifo.pop().await.unwrap().bytes, [2]);
        assert_eq!(fifo.pop().await.unwrap().bytes, [3]);
    }

    #[tokio::test]
    async fn a_dropping_buffer_pushes_its_oldest_chunk_out() {
        // the example of the pause: 5 one-second blocks hold 5 4 3 2 1; two seconds later 7 6 5 4 3
        let fifo = Fifo::new();
        let room = Duration::from_secs(5);
        for tag in 1..=5 {
            fifo.push(chunk(tag, 1), room).await;
        }
        fifo.set_dropping(true);
        fifo.push(chunk(6, 1), room).await;
        fifo.push(chunk(7, 1), room).await;
        assert_eq!(fifo.buffered(), room);
        for tag in 3..=7 {
            assert_eq!(fifo.pop().await.unwrap().bytes, [tag]);
        }
    }

    #[tokio::test]
    async fn an_empty_buffer_takes_a_chunk_longer_than_its_capacity() {
        let fifo = Fifo::new();
        assert!(fifo.push(chunk(1, 60), Duration::from_secs(1)).await);
    }

    #[tokio::test]
    async fn clearing_throws_everything_away_and_frees_a_waiting_writer() {
        let fifo = Fifo::new();
        let room = Duration::from_secs(5);
        fifo.push(chunk(1, 5), room).await;
        let writer = {
            let fifo = Arc::clone(&fifo);
            tokio::spawn(async move { fifo.push(chunk(2, 5), room).await })
        };
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(!writer.is_finished(), "the buffer is full");
        fifo.clear();
        assert!(writer.await.unwrap(), "there is room now");
        // only what came after the clearing is there
        assert_eq!(fifo.buffered(), Duration::from_secs(5));
        assert_eq!(fifo.pop().await.unwrap().bytes, [2]);
        assert!(fifo.is_empty());
    }

    #[tokio::test]
    async fn the_reader_waits_for_data() {
        let fifo = Fifo::new();
        let reader = {
            let fifo = Arc::clone(&fifo);
            tokio::spawn(async move { fifo.pop().await })
        };
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!reader.is_finished());
        fifo.push(chunk(9, 1), CAPACITY).await;
        assert_eq!(reader.await.unwrap().unwrap().bytes, [9]);
    }

    #[tokio::test]
    async fn closing_lets_the_rest_come_out_and_then_ends_the_stream() {
        let fifo = Fifo::new();
        fifo.push(chunk(1, 1), CAPACITY).await;
        fifo.push(chunk(2, 1), CAPACITY).await;
        fifo.close();
        assert!(
            !fifo.push(chunk(3, 1), CAPACITY).await,
            "nothing is added after the end"
        );
        assert_eq!(fifo.pop().await.unwrap().bytes, [1]);
        assert_eq!(fifo.pop().await.unwrap().bytes, [2]);
        assert_eq!(fifo.pop().await, None);
    }

    #[tokio::test]
    async fn closing_frees_a_waiting_reader_and_a_waiting_writer() {
        let fifo = Fifo::new();
        let reader = {
            let fifo = Arc::clone(&fifo);
            tokio::spawn(async move { fifo.pop().await })
        };
        fifo.close();
        assert_eq!(reader.await.unwrap(), None);

        let fifo = Fifo::new();
        fifo.push(chunk(1, 5), Duration::from_secs(5)).await;
        let writer = {
            let fifo = Arc::clone(&fifo);
            tokio::spawn(async move { fifo.push(chunk(2, 5), Duration::from_secs(5)).await })
        };
        tokio::time::sleep(Duration::from_millis(30)).await;
        fifo.close();
        assert!(!writer.await.unwrap());
    }

    #[tokio::test]
    async fn waiting_for_a_level() {
        let fifo = Fifo::new();
        let waiter = {
            let fifo = Arc::clone(&fifo);
            tokio::spawn(async move { fifo.wait_for(Duration::from_secs(5)).await })
        };
        fifo.push(chunk(1, 3), CAPACITY).await;
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(!waiter.is_finished(), "3 seconds are not 5");
        fifo.push(chunk(2, 3), CAPACITY).await;
        waiter.await.unwrap();

        // a closed buffer never makes anyone wait
        let fifo = Fifo::new();
        fifo.close();
        fifo.wait_for(Duration::from_secs(99)).await;
    }
}
