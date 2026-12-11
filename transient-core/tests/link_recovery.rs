//! Link recovery: a connection is the proof that the peer is alive, and it puts a `Ping`
//! of that peer in this node's mailbox — so the jobs waiting for it (`commJobs`) can be
//! launched without the recovering process having to start up and announce itself.
//!
//! The consumer side (`Ping` -> `launch_jobs_for_node`) is the existing machinery, tested
//! in `restart.rs`; what is new are the sources of `Ping` events: an incoming connection
//! (`serve_connection`) and a successful reconnection (`reconnect_if_closed`). This test
//! covers the first one; both are local mailbox writes, with no network traffic.

use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use transient_core::*;

fn wait_for<T: Clone>(out: &Arc<Mutex<Vec<T>>>, n: usize) -> Vec<T> {
    let t0 = Instant::now();
    while out.lock().unwrap().len() < n && t0.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(10));
    }
    out.lock().unwrap().clone()
}

/// A node whose program records every `Ping` that arrives in its mailbox: the same read
/// `commJobs` does, inside a `tdo!` (the value is not logged, so it cannot go through
/// `local`; only the final `()` is)
fn ping_reader(seen: Arc<Mutex<Vec<Node>>>) -> Cloud<()> {
    local(tdo! {
        let Ping(peer) = get_mailbox::<Ping>();
        lift({ let seen = seen.clone(); move || seen.lock().unwrap().push(peer.clone()) })
    })
}

/// Completes the node-to-node handshake (`CLOS`) with the node listening on `port`, as another node would.
/// The peer it announces is not one of the known nodes: a connection is enough to prove it is alive.
fn clos_handshake(port: u16) {
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.write_all(b"CLOS cookie1 b \r\nHost: 127.0.0.1\r\nPort: 9899\r\n\r\n").unwrap();
    let mut ok = [0u8; 2];
    s.read_exact(&mut ok).unwrap();
    assert_eq!(&ok, b"OK");
    // the socket is kept open a moment and then closed: the node reads until EOF, which only
    // marks that connection as dead — the `Ping` was already put in the mailbox at the handshake
    std::thread::sleep(Duration::from_millis(300));
}

#[test]
fn an_incoming_connection_puts_a_ping_of_the_peer_in_the_mailbox() {
    let port = 9781;
    let a = create_node("127.0.0.1", port);
    let seen = Arc::new(Mutex::new(Vec::new()));
    init_web_app(a.clone(), ping_reader(seen.clone())).run(&mut Ctx::new());
    std::thread::sleep(Duration::from_millis(300)); // the listener is up

    clos_handshake(port);

    let seen = wait_for(&seen, 1);
    assert_eq!(seen.len(), 1, "the handshake did not put a Ping in the mailbox");
    assert_eq!((seen[0].host.as_str(), seen[0].port), ("127.0.0.1", 9899));
}
