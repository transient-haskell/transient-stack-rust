//! Where the tasks run. With `tokio-sched` a task is a Tokio task on a multi-thread runtime (without it, a thread of the
//! operating system); in the browser there are none: a task is a callback that the event loop calls and that runs to the end,
//! and a computation that has to wait (a delay, an event) leaves its continuation in a task that is called later. It is how
//! the green threads of GHCJS work, and what `detach` needs to start the rest of a computation somewhere else.

use std::time::Duration;

/// A piece of work: the rest of a computation, with its state
pub(crate) type Task = Box<dyn FnOnce() + Send + 'static>;

/// Runs `task` in another thread after `delay`
#[cfg(all(not(target_arch = "wasm32"), feature = "tokio-sched"))]
pub(crate) fn spawn_after(delay: Duration, task: Task) {
    let current = tokio::runtime::Handle::try_current().ok();
    let on_worker = current.as_ref().map_or(true, |h| matches!(h.runtime_flavor(), tokio::runtime::RuntimeFlavor::MultiThread));
    let run = async move {
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        if on_worker {
            tokio::task::block_in_place(task);
        } else {
            let _ = tokio::task::spawn_blocking(task);
        }
    };
    match current {
        Some(handle) => {
            handle.spawn(run);
        }
        None => {
            tokio_runtime().spawn(run);
        }
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "tokio-sched"))]
fn tokio_runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
    RUNTIME.get_or_init(|| {
        let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).max(4);
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(workers)
            .enable_time()
            .build()
            .expect("tokio runtime")
    })
}

#[cfg(all(not(target_arch = "wasm32"), not(feature = "tokio-sched")))]
pub(crate) fn spawn_after(delay: Duration, task: Task) {
    std::thread::spawn(move || {
        std::thread::sleep(delay);
        task()
    });
}

/// Runs `task` as soon as the event loop is free
#[cfg(target_arch = "wasm32")]
pub(crate) fn spawn(task: Task) {
    browser::queue_microtask(wasm_bindgen::closure::Closure::once_into_js(task));
}

/// Runs `task` in the event loop after `delay`
#[cfg(target_arch = "wasm32")]
pub(crate) fn spawn_after(delay: Duration, task: Task) {
    if delay.is_zero() {
        spawn(task)
    } else {
        browser::set_timeout(wasm_bindgen::closure::Closure::once_into_js(task), delay.as_secs_f64() * 1000.0);
    }
}

#[cfg(target_arch = "wasm32")]
mod browser {
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_name = queueMicrotask)]
        pub fn queue_microtask(task: JsValue);
        #[wasm_bindgen(js_name = setTimeout)]
        pub fn set_timeout(task: JsValue, milliseconds: f64);
    }
}
