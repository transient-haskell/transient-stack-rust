//! Shared by the tests that run a program in four nodes of the same process (`cleanup.rs`, `distributed.rs`): each node has
//! its own port and closure table, and they talk over TCP. The same program runs in all of them: it waits for the start
//! signal (only the leader receives it; the others read it from the log), and the leader records the result.
#![allow(dead_code)]

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use transient_core::*;

pub fn wait_for<T: Clone>(out: &Arc<Mutex<Vec<T>>>, n: usize) -> Vec<T> {
    let t0 = Instant::now();
    while out.lock().unwrap().len() < n && t0.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(10));
    }
    out.lock().unwrap().clone()
}

/// Starts the program in four nodes of ports `base`..`base + 3` and gives the start signal to the leader (`base`). `program` gets
/// the nodes (the leader is the first one) and the vector where to record
pub fn run_in_four_nodes<T: Clone + Send + 'static>(
    base: u16,
    program: impl Fn(Vec<Node>, Arc<Mutex<Vec<T>>>) -> Cloud<()>,
) -> Arc<Mutex<Vec<T>>> {
    let nodes: Vec<Node> = (0..4).map(|i| create_node("127.0.0.1", base + i)).collect();
    let out = Arc::new(Mutex::new(Vec::new()));
    for n in nodes.iter().rev() {
        init_web_app(n.clone(), program(nodes.clone(), out.clone())).run(&mut Ctx::new());
    }
    std::thread::sleep(Duration::from_millis(300));
    put_mailbox_key(format!("go-{base}"), "go".to_string());
    out
}

/// The start signal of each node: only the leader gets it
pub fn go() -> Cloud<String> {
    cdo! {
        let me = on_all(get_my_node());
        local(get_mailbox_key::<String, String>(format!("go-{}", me.port)))
    }
}

/// Fails loudly if a step runs in the wrong node (`shouldRunIn`)
pub fn should_run_in(node: Node) -> Cloud<()> {
    local(tdo! {
        [node]
        let me = get_my_node();
        Trans::new({ let node = node.clone(); move |_| { assert_eq!(me, node, "running in the wrong node"); Some(()) } })
    })
}

pub type Starts = Arc<Mutex<Vec<(u16, ThreadHandle)>>>;

/// Records, in each node, the thread from which the calls start
pub fn track(starts: Starts) -> Cloud<()> {
    cdo! {
        [starts]
        let me = on_all(get_my_node());
        on_all(tdo! { [starts, me] let h = thread_handle(); lift_io({ let (starts, me) = (starts.clone(), me.clone()); move || starts.lock().unwrap().push((me.port, h.clone())) }) })
    }
}

/// When the computation has ended nothing hangs from the thread where the calls started, in any node: no threads and no
/// endpoints waiting for messages (the cleanup of the endpoints of the calls)
pub fn assert_nothing_hangs(starts: &Starts) {
    assert!(starts.lock().unwrap().len() >= 2, "the start of the calls was not recorded in the caller and in the called node");
    let t0 = Instant::now();
    let hanging = || starts.lock().unwrap().iter().filter(|(_, h)| h.has_children()).map(|(p, h)| format!("node {p}:\n{}", h.show_threads())).collect::<Vec<_>>();
    while !hanging().is_empty() && t0.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(hanging().is_empty(), "threads or endpoints left:\n{}", hanging().join("\n"));
}

