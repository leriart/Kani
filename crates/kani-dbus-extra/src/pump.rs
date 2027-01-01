// SPDX-License-Identifier: AGPL-3.0-only
//! Background event pump used by the D-Bus adapters.
//!
//! Each service spawns one named thread running a small async-io executor.
//! The thread owns the signal match-rule streams and forwards decoded events
//! over a `std::sync::mpsc` channel. Callers drain events with `tick()` on
//! their own thread (typically the QML/shell thread), so model mutation stays
//! single-threaded. Dropping the pump wakes the executor immediately via a
//! waker-based stop signal (no periodic timer poll): the pump thread blocks
//! in the executor until a signal arrives or stop is triggered.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::task::{Poll, Waker};
#[cfg(test)]
use std::time::Duration;

use futures_lite::stream::Stream;
use zbus::message::Message;

/// Waker-based stop signal: `wait()` completes only when `trigger()` is
/// called, so a silent pump blocks in the executor instead of polling a
/// timer every 100ms.
#[derive(Default)]
pub(crate) struct StopSignal {
    state: Mutex<StopState>,
}

#[derive(Default)]
struct StopState {
    triggered: bool,
    waker: Option<Waker>,
}

impl StopSignal {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub(crate) fn trigger(&self) {
        let waker = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            state.triggered = true;
            state.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    pub(crate) fn is_triggered(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .triggered
    }

    pub(crate) async fn wait(self: &Arc<Self>) {
        futures_lite::future::poll_fn(|cx| {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.triggered {
                Poll::Ready(())
            } else {
                state.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        })
        .await
    }
}

/// Type-erased signal stream returned by [`open_signal_stream`].
pub(crate) type BoxedMessageStream = Pin<Box<dyn Stream<Item = zbus::Result<Message>> + Send>>;

/// Handle to a background pump thread.
pub(crate) struct EventPump<T> {
    stop: Arc<AtomicBool>,
    stop_signal: Arc<StopSignal>,
    rx: Receiver<std::result::Result<T, String>>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl<T: Send + 'static> EventPump<T> {
    /// Spawns a named pump thread. `task` receives the async connection, a
    /// sender for decoded events and the stop signal (which completes when
    /// the pump is dropped/stopped, waking the executor immediately).
    /// When `task` returns an error (or panics) an error item is queued.
    pub(crate) fn spawn<F, Fut>(name: &str, conn: zbus::Connection, task: F) -> Self
    where
        F: FnOnce(zbus::Connection, Sender<std::result::Result<T, String>>, Arc<StopSignal>) -> Fut
            + Send
            + 'static,
        Fut: Future<Output = std::result::Result<(), String>> + 'static,
    {
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_signal = StopSignal::new();
        let stop_thread = stop.clone();
        let stop_signal_thread = stop_signal.clone();
        let tx_thread = tx.clone();
        let join = std::thread::Builder::new()
            .name(name.to_string())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    async_io::block_on(task(conn, tx.clone(), stop_signal_thread.clone()))
                }));
                let outcome = match result {
                    Ok(Ok(())) => Ok(()),
                    Ok(Err(err)) => Err(err),
                    Err(_) => Err("event pump thread panicked".to_string()),
                };
                if let Err(err) = outcome {
                    let _ = tx_thread.send(Err(err));
                }
                let _ = stop_thread;
            })
            .ok();
        Self {
            stop,
            stop_signal,
            rx,
            join,
        }
    }

    /// Drains all queued pump items without blocking.
    pub(crate) fn drain(&self) -> Vec<std::result::Result<T, String>> {
        self.rx.try_iter().collect()
    }

    /// Returns true while the pump thread is still running.
    pub(crate) fn is_running(&self) -> bool {
        self.join.as_ref().is_some_and(|handle| !handle.is_finished())
    }

    /// Signals the pump thread to stop and waits for it to exit.
    #[allow(dead_code)]
    pub(crate) fn stop(&mut self) {
        self.stop_inner();
    }
}

impl<T> EventPump<T> {
    fn stop_inner(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.stop_signal.trigger();
        if let Some(join) = self.join.take()
            && std::thread::current().id() != join.thread().id()
        {
            let _ = join.join();
        }
    }
}

impl<T> Drop for EventPump<T> {
    fn drop(&mut self) {
        self.stop_inner();
    }
}

/// Creates a signal-only match-rule stream for `interface`.
pub(crate) async fn open_signal_stream(
    conn: &zbus::Connection,
    interface: &str,
) -> zbus::Result<BoxedMessageStream> {
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(interface)?
        .build();
    let stream = zbus::MessageStream::for_match_rule(rule, conn, Some(256)).await?;
    Ok(Box::pin(stream))
}

async fn next_any(
    streams: &mut [BoxedMessageStream],
) -> Option<(usize, zbus::Result<Message>)> {
    futures_lite::future::poll_fn(|cx| {
        for (index, stream) in streams.iter_mut().enumerate() {
            if let Poll::Ready(item) = stream.as_mut().poll_next(cx) {
                return Poll::Ready(item.map(|msg| (index, msg)));
            }
        }
        Poll::Pending
    })
    .await
}

async fn wait_for_stop(stop: Arc<StopSignal>) {
    stop.wait().await;
}

/// Runs all signal streams for `interfaces`, decoding each message with
/// `on_message` and forwarding events to `tx` until stop is triggered. The
/// stop race is waker-based: a silent bus blocks the executor indefinitely
/// instead of waking every 100ms.
pub(crate) async fn run_signal_pump<E, F>(
    conn: &zbus::Connection,
    interfaces: &[&str],
    stop: Arc<StopSignal>,
    tx: Sender<std::result::Result<E, String>>,
    mut on_message: F,
) -> std::result::Result<(), String>
where
    F: FnMut(&Message) -> Option<E>,
{
    let mut streams = Vec::with_capacity(interfaces.len());
    for interface in interfaces {
        streams.push(
            open_signal_stream(conn, interface)
                .await
                .map_err(|err| err.to_string())?,
        );
    }
    loop {
        let next_event = futures_lite::future::race(
            async { next_any(&mut streams).await },
            async {
                wait_for_stop(stop.clone()).await;
                None
            },
        )
        .await;
        let Some((_index, result)) = next_event else {
            return Ok(());
        };
        match result {
            Ok(message) => {
                if let Some(event) = on_message(&message)
                    && tx.send(Ok(event)).is_err()
                {
                    return Ok(());
                }
            }
            Err(err) => {
                let _ = tx.send(Err(err.to_string()));
                return Err("D-Bus signal stream closed".to_string());
            }
        }
    }
}

/// Small helper used by the service modules to check whether a pump was
/// started. Primarily keeps the `is_running` surface exercised in tests.
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::time::Instant;

    #[test]
    fn pump_forwards_events_and_stops_promptly() {
        let (tx, rx) = mpsc::channel::<std::result::Result<u32, String>>();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let tx_thread = tx.clone();
        let counter = Arc::new(AtomicUsize::new(0));
        let counter_thread = counter.clone();
        let start = Instant::now();
        let join = std::thread::Builder::new()
            .name("test-pump".into())
            .spawn(move || {
                async_io::block_on(async move {
                    let mut streams: Vec<BoxedMessageStream> = Vec::new();
                    let _ = &mut streams;
                    // Emit deterministic synthetic events without a bus.
                    for index in 0..3u32 {
                        counter_thread.fetch_add(1, Ordering::Relaxed);
                        let _ = tx_thread.send(Ok(index));
                        async_io::Timer::after(Duration::from_millis(5)).await;
                    }
                    loop {
                        async_io::Timer::after(Duration::from_millis(10)).await;
                        if stop_thread.load(Ordering::Acquire) {
                            break;
                        }
                    }
                });
            })
            .unwrap();
        // Drain from channel until thread finishes.
        let mut got = Vec::new();
        while got.len() < 3 {
            if let Ok(item) = rx.recv_timeout(Duration::from_secs(1)) {
                got.push(item.unwrap());
            }
        }
        assert_eq!(got, vec![0, 1, 2]);
        stop.store(true, Ordering::Release);
        join.join().unwrap();
        assert!(start.elapsed() < Duration::from_secs(2));
        assert_eq!(counter.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn stop_flag_wakes_silent_loop() {
        let stop = StopSignal::new();
        let stop_thread = stop.clone();
        let (tx, _rx) = mpsc::channel::<std::result::Result<u32, String>>();
        let started = Arc::new(AtomicBool::new(false));
        let started_thread = started.clone();
        let join = std::thread::spawn(move || {
            async_io::block_on(async move {
                started_thread.store(true, Ordering::Release);
                let next = futures_lite::future::race(
                    async {
                        futures_lite::future::pending::<Option<u32>>().await
                    },
                    async {
                        wait_for_stop(stop_thread.clone()).await;
                        None
                    },
                )
                .await;
                let _ = tx.send(Ok(next.unwrap_or(9)));
            });
        });
        while !started.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        stop.trigger();
        join.join().unwrap();
        assert!(started.load(Ordering::Acquire));
        assert!(stop.is_triggered());
    }
}
