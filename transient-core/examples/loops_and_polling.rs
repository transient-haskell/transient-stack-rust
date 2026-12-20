//! Loops and polling: three cases where an active object has a `loop { sleep; ... }`, and what each one becomes in Transient.
//!
//! ```text
//! cargo run --offline --example loops_and_polling
//! ```
//!
//! 1. A source that has to be polled (a driver with `read()` and no callbacks): `sample`.
//! 2. A periodic task (a thread that ticks every interval): `wait_events`.
//! 3. A loop with state (retry with backoff until it works): a recursive function whose state is a parameter.
//!
//! Each case runs as an object (a thread with a loop) and as a component, and the program asserts both give the same items.
//! See `book/OBJECTS-AND-COMPONENTS.md`.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Duration;
use transient_core::*;

const STEP: Duration = Duration::from_millis(40);

/// Runs a component for `time` and returns what it produced. The stream of a component has no end of its own.
fn gather<A: Send + 'static>(time: Duration, c: Trans<A>) -> Vec<A> {
    keep_all(collect_for(usize::MAX, Some(time), c)).remove(0)
}

// ---- 1. polled source -------------------------------------------------------------------------------------------

/// A driver without callbacks: each `read()` gives the current value.
fn driver() -> impl Fn() -> f64 + Send + Sync + 'static {
    let n = AtomicUsize::new(0);
    move || [20.0, 20.0, 35.0, 35.0, 25.0][n.fetch_add(1, Ordering::SeqCst).min(4)]
}

fn polled_object() -> Vec<f64> {
    let (tx, rx) = mpsc::channel();
    let read = driver();
    thread::spawn(move || {
        let mut last = None; // the state of the loop: a variable of the thread
        loop {
            let v = read();
            if last != Some(v) {
                last = Some(v);
                if tx.send(v).is_err() {
                    break; // nobody listens: the loop has to know when to end
                }
            }
            thread::sleep(STEP);
        }
    });
    rx.iter().take(3).collect()
}

fn polled_component() -> Vec<f64> {
    // `sample` is the loop: it gives the value, and then each change. It stops when the consumer ends the stream.
    gather(STEP * 8, sample(driver(), STEP))
}

// ---- 2. periodic task -------------------------------------------------------------------------------------------

fn ticks_object() -> Vec<usize> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        for n in 0.. {
            thread::sleep(STEP);
            if tx.send(n).is_err() {
                break;
            }
        }
    });
    rx.iter().take(4).collect()
}

fn ticks_component() -> Vec<usize> {
    let n = Arc::new(AtomicUsize::new(0));
    // an infinite stream: each value of the closure goes on in its own thread
    let ticks = wait_events(move || {
        thread::sleep(STEP);
        n.fetch_add(1, Ordering::SeqCst)
    });
    let mut v = gather(STEP * 4 + STEP / 2, ticks);
    v.sort(); // each item arrives in its own thread: the order of arrival is not guaranteed
    v
}

// ---- 3. loop with state: retry with backoff ---------------------------------------------------------------------

/// The service that is not ready until the third attempt
fn try_connect(attempt: usize) -> bool {
    attempt >= 3
}

fn retry_object() -> usize {
    let mut attempt = 0; // the state of the loop
    loop {
        if try_connect(attempt) {
            return attempt;
        }
        attempt += 1;
        thread::sleep(STEP * attempt as u32);
    }
}

/// The loop is a recursive call; the state is its parameter. No thread blocks while it waits.
fn connect(attempt: usize) -> Trans<usize> {
    tdo! {
        let ok = lift(move || try_connect(attempt));
        match ok {
            true => once(attempt),
            false => tdo! { sleep(STEP * (attempt as u32 + 1)); connect(attempt + 1) },
        }
    }
}

fn main() {
    let (a, b) = (polled_object(), polled_component());
    println!("1. polled source   object: {a:?}   component: {b:?}");
    assert_eq!(a, b);

    let (a, b) = (ticks_object(), ticks_component());
    println!("2. periodic task   object: {a:?}   component: {b:?}");
    assert_eq!(a, b);

    let a = retry_object();
    let b = keep_all(connect(0)).remove(0);
    println!("3. retry           object: {a}   component: {b}");
    assert_eq!(a, b);
}
