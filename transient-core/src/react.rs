//! `react`: inversion of control reversed. An external `callback` becomes the point where the computation goes on.

use super::*;
use std::time::Duration;

/// Listeners that keep alive the node where they were registered, by identifier (`rcallbacks` in Haskell)
#[derive(Default)]
pub(crate) struct Callbacks(Mutex<Vec<(String, Arc<TNode>)>>);

/// Runs the rest of the computation registered in `cont`, with `event`, **in the current thread** and hanging as a child of
/// the node of `cont`. It is what each call to the callback of `react` does (`runContCleanup` after `hangFrom`).
pub(crate) fn run_callback<E: Send + 'static>(cont: &Ctx, event: E, site: Site) {
    if cont.node.cancelled() {
        return;
    }
    let mut c = cont.clone();
    c.node = if cont.free { TNode::detached(Some(site)) } else { TNode::child(&cont.node, true, Some(site)) };
    let fs = std::mem::replace(&mut c.fcomp, Cons::nil());
    run_thread(&mut c, &fs, Box::new(event));
}

/// Turns a callback registration into a computation: `set_handler` receives the function `cb` that has to be called
/// with each event; each time it is called, the rest of the computation goes on with the value of the event and `cb`
/// returns what `response` gives. The rest runs **in the thread that calls `cb`**, hanging as a child of the thread
/// that called `react`.
///
/// As in `reactId`: `keep` makes the thread that called stay alive while the listener exists, so `collect`
/// and `keep_all` wait until it is removed with `del_listener`. `id` identifies the listener: a new one with the same
/// `id` replaces the previous one (and frees its thread).
#[track_caller]
pub fn react_id<E, R>(
    keep: bool,
    id: &str,
    set_handler: impl Fn(Arc<dyn Fn(E) -> R + Send + Sync>) + Send + Sync + 'static,
    response: impl Fn() -> R + Send + Sync + 'static,
) -> Trans<E>
where
    E: Send + 'static,
    R: 'static,
{
    react_id_at(std::panic::Location::caller(), keep, id, set_handler, response)
}

/// `react_id` whose threads are born at `site`
fn react_id_at<E, R>(
    site: Site,
    keep: bool,
    id: &str,
    set_handler: impl Fn(Arc<dyn Fn(E) -> R + Send + Sync>) + Send + Sync + 'static,
    response: impl Fn() -> R + Send + Sync + 'static,
) -> Trans<E>
where
    E: Send + 'static,
    R: 'static,
{
    let (id, set_handler, response) = (id.to_string(), Arc::new(set_handler), Arc::new(response));
    Trans::new(move |ctx| {
        if ctx.mode != Mode::Remote {
            ctx.mode = Mode::Parallel;
        }
        if keep {
            let previous = {
                let mut cbs = ctx.callbacks.0.lock().unwrap();
                let (previous, mut kept): (Vec<_>, Vec<_>) = cbs.drain(..).partition(|(i, _)| *i == id);
                ctx.node.add_listener();
                kept.push((id.clone(), ctx.node.clone()));
                *cbs = kept;
                previous
            };
            // outside the lock: the node can become quiet and run hooks
            previous.iter().for_each(|(_, n)| n.remove_listener());
        }
        let (cont, response) = (ctx.clone(), response.clone());
        set_handler(Arc::new(move |event: E| {
            run_callback(&cont, event, site);
            response()
        }));
        None
    })
}

/// `react` with an anonymous identifier of its own (`react`). It keeps the thread tree alive while the listener exists;
/// an anonymous listener can not be removed with `del_listener`, so a `collect` or a `keep_all` that contain it
/// do not end by themselves: use `end_collect`, `exit`, or `react_id` with an identifier.
#[track_caller]
pub fn react<E, R>(
    set_handler: impl Fn(Arc<dyn Fn(E) -> R + Send + Sync>) + Send + Sync + 'static,
    response: impl Fn() -> R + Send + Sync + 'static,
) -> Trans<E>
where
    E: Send + 'static,
    R: 'static,
{
    let (set_handler, response) = (Arc::new(set_handler), Arc::new(response));
    let site = std::panic::Location::caller();
    Trans::new(move |ctx| {
        let (h, r) = (set_handler.clone(), response.clone());
        react_id_at(site, true, &format!("react {}", gen_new_id()), move |cb| h(cb), move || r()).run(ctx)
    })
}

/// `react` whose response does not matter (`react1`)
#[track_caller]
pub fn react1<E: Send + 'static>(set_handler: impl Fn(Arc<dyn Fn(E) + Send + Sync>) + Send + Sync + 'static) -> Trans<E> {
    react(set_handler, || ())
}

/// `react` that does not keep the tree alive: a `collect` or a `keep_all` can end before any
/// event arrives (Haskell's `react`, which is `reactId False`)
#[track_caller]
pub fn react_nokeep<E, R>(
    set_handler: impl Fn(Arc<dyn Fn(E) -> R + Send + Sync>) + Send + Sync + 'static,
    response: impl Fn() -> R + Send + Sync + 'static,
) -> Trans<E>
where
    E: Send + 'static,
    R: 'static,
{
    react_id(false, "", set_handler, response)
}

/// `await` of a future inside a computation: the rest of the computation goes on with its output.
///
/// `fut` makes the future (it is called each time the computation runs, so that every run has its own). The future runs on the
/// runtime of Tokio and **no thread waits for it**; when it completes, the rest of the computation goes on in the Tokio worker
/// that finished it, so it must not block (what blocks goes in `async_`).
///
/// While the future is pending the thread tree is held, so `keep`, `keep_all` and `collect` wait for it; once it has
/// completed the listener is removed, so they can end. Awaits that run at the same time do not interfere: each has an
/// identifier of its own, so `await_future(a) + await_future(b)` takes as long as the slower one.
///
/// ```ignore
/// tdo! {
///     let body = await_future(|| async { reqwest::get("https://example.com").await.unwrap().text().await.unwrap() });
///     lift(move || println!("{body}"))
/// }
/// ```
#[cfg(all(not(target_arch = "wasm32"), feature = "tokio-sched"))]
#[track_caller]
pub fn await_future<A, F>(fut: impl Fn() -> F + Send + Sync + 'static) -> Trans<A>
where
    A: Clone + Send + Sync + 'static,
    F: std::future::Future<Output = A> + Send + 'static,
{
    let fut = Arc::new(fut);
    let site = std::panic::Location::caller();
    Trans::new(move |ctx| {
        let (id, fut) = (format!("await {}", gen_new_id()), fut.clone());
        tdo! {
            [id, fut]
            let x = react_id_at(site, true, &id, { let fut = fut.clone(); move |cb| sched::spawn_future({ let f = fut(); async move { cb(f.await) } }) }, || ());
            del_listener(&id);
            once(x)
        }
        .run(ctx)
    })
}

/// Removes the listener `id` (`delListener`): its node stops waiting and the tree can become quiet
pub fn del_listener(id: &str) -> Trans<()> {
    let id = id.to_string();
    Trans::new(move |ctx| {
        let removed: Vec<_> = {
            let mut cbs = ctx.callbacks.0.lock().unwrap();
            let (removed, kept): (Vec<_>, Vec<_>) = cbs.drain(..).partition(|(i, _)| *i == id);
            *cbs = kept;
            removed
        };
        removed.iter().for_each(|(_, n)| n.remove_listener());
        Some(())
    })
}

/// The threads of `wait_events` do not hang from the tree (`spawn`): they are not waited for or cancelled
pub fn spawn<A: Send + 'static>(io: impl Fn() -> A + Send + Sync + 'static) -> Trans<A> {
    free_threads(wait_events(io))
}

/// A stream with the value of `action` each time it changes, checked every `interval`. The first one arrives at once.
pub fn sample<A>(action: impl Fn() -> A + Send + Sync + 'static, interval: Duration) -> Trans<A>
where
    A: Clone + PartialEq + Send + Sync + 'static,
{
    let action = Arc::new(action);
    Trans::new(move |ctx| {
        let first = action();
        let prev = Arc::new(Mutex::new(first.clone()));
        let action = action.clone();
        // The loop looks at the cancellation of its node on every turn: a thread cannot be killed from outside, so
        // `kill_branch`, `kill_children` or the end of a `collect_for` stop it only if the loop asks (in Haskell
        // `killThreads` interrupts the thread).
        let node = ctx.node.clone();
        let changes = parallel(move || loop {
            if node.cancelled() {
                return StreamData::Done;
            }
            thread::sleep(interval);
            let v = action();
            let mut p = prev.lock().unwrap();
            if *p != v {
                *p = v.clone();
                return StreamData::More(v);
            }
        })
        .map(|s| match s {
            StreamData::More(x) | StreamData::Last(x) => x,
            StreamData::Done => unreachable!(),
        });
        or(changes, once(first)).run(ctx)
    })
}

/// `parallel(io)` for a socket: the same stream (each `More` goes on in its own thread, and `Done` ends it), but while the socket
/// has nothing to read **no thread waits**: the continuation stays parked in the reactor, as in `react`, and `io` (which reads
/// and does not wait) is called when there is data. If `buffered` says that what is already read in memory has the next
/// message, `io` is called at once. An encrypted socket can not be watched and keeps a thread, as `parallel` does.
pub(crate) fn parallel_socket<A: Send + 'static>(
    stream: Stream,
    buffered: impl Fn() -> bool + Send + Sync + 'static,
    io: impl Fn() -> StreamData<A> + Send + Sync + 'static,
) -> Trans<StreamData<A>> {
    let (io, buffered) = (Arc::new(io), Arc::new(buffered));
    let stream = Arc::new(stream);
    Trans::new(move |ctx| {
        #[cfg(all(unix, not(target_arch = "wasm32"), feature = "tokio-sched"))]
        if let Some(tcp) = stream.plain_socket() {
            let _ = tcp.set_read_timeout(Some(crate::net::READ_TIMEOUT));
            if ctx.mode != Mode::Remote {
                ctx.mode = Mode::Parallel;
            }
            ctx.node.add_listener();
            pump(ctx.clone(), stream.clone(), buffered.clone(), io.clone());
            return None;
        }
        let io = io.clone();
        parallel(move || io()).run(ctx)
    })
}

#[cfg(all(unix, not(target_arch = "wasm32"), feature = "tokio-sched"))]
fn pump<A: Send + 'static>(
    cont: Ctx,
    stream: Arc<Stream>,
    buffered: Arc<impl Fn() -> bool + Send + Sync + 'static>,
    io: Arc<impl Fn() -> StreamData<A> + Send + Sync + 'static>,
) {
    loop {
        if cont.node.cancelled() {
            return;
        }
        if !buffered() {
            let (c, s, b, i) = (cont.clone(), stream.clone(), buffered.clone(), io.clone());
            if stream.plain_socket().is_some_and(|tcp| crate::sched::on_readable(tcp, Box::new(move || pump_read(c, s, b, i)))) {
                return;
            }
        }
        if !read_one(&cont, &io) {
            return;
        }
    }
}

/// The wait is over: reads one message and goes on watching
#[cfg(all(unix, not(target_arch = "wasm32"), feature = "tokio-sched"))]
fn pump_read<A: Send + 'static>(
    cont: Ctx,
    stream: Arc<Stream>,
    buffered: Arc<impl Fn() -> bool + Send + Sync + 'static>,
    io: Arc<impl Fn() -> StreamData<A> + Send + Sync + 'static>,
) {
    if cont.node.cancelled() || read_one(&cont, &io) {
        pump(cont, stream, buffered, io)
    }
}

/// Calls `io` once and hands the result to the continuation in a thread of its own. `false` when the stream has ended
#[cfg(all(unix, not(target_arch = "wasm32"), feature = "tokio-sched"))]
fn read_one<A: Send + 'static>(cont: &Ctx, io: &Arc<impl Fn() -> StreamData<A> + Send + Sync + 'static>) -> bool {
    // the socket has data (that is what the wait was for): `io` reads it, and the timeout of the socket bounds the rest of a message
    let (event, more) = match io() {
        StreamData::More(x) => (Some(StreamData::More(x)), true),
        last @ StreamData::Last(_) => (Some(last), false),
        StreamData::Done => (None, false),
    };
    if let Some(e) = event {
        let c = cont.clone();
        crate::sched::spawn_after(Duration::ZERO, Box::new(move || run_callback(&c, e, std::panic::Location::caller())));
    }
    if !more {
        cont.node.remove_listener();
    }
    more
}

/// Goes on when the connection that was just accepted has something to read, **without a thread waiting for it**: the
/// continuation stays parked in the reactor, as in `react`. The first line of a client is then read without waiting.
/// (A socket that can not be watched goes on at once.)
pub(crate) fn when_readable(socket: Arc<Mutex<Option<std::net::TcpStream>>>) -> Trans<()> {
    Trans::new(move |ctx| {
        #[cfg(all(unix, not(target_arch = "wasm32"), feature = "tokio-sched"))]
        {
            let guard = socket.lock().unwrap();
            let tcp = guard.as_ref()?;
            ctx.node.add_listener();
            let cont = ctx.clone();
            let ready = Box::new({
                let cont = cont.clone();
                move || {
                    run_callback(&cont, (), std::panic::Location::caller());
                    cont.node.remove_listener();
                }
            });
            if crate::sched::on_readable(tcp, ready) {
                return None;
            }
            ctx.node.remove_listener();
        }
        let _ = &socket;
        Some(())
    })
}
