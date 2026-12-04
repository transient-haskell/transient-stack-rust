//! Where the tasks run. With `tokio-sched` a task is a Tokio task on a multi-thread runtime (without it, a thread of the
//! operating system); in the browser there are none: a task is a callback that the event loop calls and that runs to the end,
//! and a computation that has to wait (a delay, an event) leaves its continuation in a task that is called later. It is how
//! the green threads of GHCJS work, and what `detach` needs to start the rest of a computation somewhere else.

use std::time::Duration;

/// A piece of work: the rest of a computation, with its state
pub(crate) type Task = Box<dyn FnOnce() + Send + 'static>;

/// Runs `task` in another thread after `delay`. A task is the rest of a computation: its steps are short and do not wait (what
/// can block goes in `blocking`), so it runs on a worker of Tokio as it is, and thousands of them share the workers.
#[cfg(all(not(target_arch = "wasm32"), feature = "tokio-sched"))]
pub(crate) fn spawn_after(delay: Duration, task: Task) {
    let run = async move {
        if !delay.is_zero() {
            tokio::time::sleep(delay).await;
        }
        task()
    };
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => handle.spawn(run),
        Err(_) => tokio_runtime().spawn(run),
    };
}

/// Runs a future on the runtime of Tokio (the one of the worker that calls, or the one of the scheduler)
#[cfg(all(not(target_arch = "wasm32"), feature = "tokio-sched"))]
pub(crate) fn spawn_future(f: impl std::future::Future<Output = ()> + Send + 'static) {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => handle.spawn(f),
        Err(_) => tokio_runtime().spawn(f),
    };
}

/// Runs `f`, which can block (the `io` of `async_`, `parallel`, `wait_events`), without holding a worker of Tokio: the runtime
/// hands the worker's queue to another thread while `f` blocks. Outside a worker it is called as it is.
#[cfg(all(not(target_arch = "wasm32"), feature = "tokio-sched"))]
pub(crate) fn blocking<A>(f: impl FnOnce() -> A) -> A {
    match tokio::runtime::Handle::try_current() {
        Ok(h) if matches!(h.runtime_flavor(), tokio::runtime::RuntimeFlavor::MultiThread) => tokio::task::block_in_place(f),
        _ => f(),
    }
}

#[cfg(any(target_arch = "wasm32", not(feature = "tokio-sched")))]
pub(crate) fn blocking<A>(f: impl FnOnce() -> A) -> A {
    f()
}

#[cfg(all(not(target_arch = "wasm32"), feature = "tokio-sched"))]
fn tokio_runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
    RUNTIME.get_or_init(|| {
        let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).max(4);
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(workers)
            .enable_all()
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

/// Calls `ready` when the socket `tcp` has data to read (or the other end closed it), without a thread waiting for it:
/// the wait is in the reactor of Tokio. `ready` is called once; to go on waiting, ask again. It gives `false` if `stream`
/// can not be watched (encrypted: the bytes of the socket are not the ones of the stream), and then `ready` is not called.
#[cfg(all(unix, not(target_arch = "wasm32"), feature = "tokio-sched"))]
pub(crate) fn on_readable(tcp: &std::net::TcpStream, ready: Task) -> bool {
    use std::os::fd::{AsRawFd, OwnedFd};
    let Ok(tcp) = tcp.try_clone() else { return false };
    let handle = tokio::runtime::Handle::try_current().unwrap_or_else(|_| tokio_runtime().handle().clone());
    handle.spawn(async move {
        // the `OwnedFd` lives as long as the registration
        if let Ok(fd) = unsafe { tokio::io::unix::AsyncFd::register_with_interest(OwnedFd::from(tcp), tokio::io::Interest::READABLE) } {
            // peek does not consume: the reader takes what is there after this returns
            let _ = fd
                .async_io(tokio::io::Interest::READABLE, |fd| {
                    let mut b = [0u8; 1];
                    match unsafe { libc::recv(fd.as_raw_fd(), b.as_mut_ptr().cast(), 1, libc::MSG_PEEK | libc::MSG_DONTWAIT) } {
                        -1 => Err(std::io::Error::last_os_error()),
                        n => Ok(n),
                    }
                })
                .await;
        }
        spawn_after(Duration::ZERO, ready);
    });
    true
}
