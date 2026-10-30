//! The program `distribStream` of the README of Transient (`examples/stream.rs`): a stream from all the nodes of a cluster (`clustered`).

mod common;
use common::*;
use std::time::Duration;

fn tmp(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("transient-stream-{name}-{}", std::process::id()))
}

/// `fire` in the console of a node makes every node of the cluster stream "hello world" to it: its own ten and the ten of the other
#[test]
fn fire_streams_hello_world_from_every_node() {
    let (pa, pb) = (free_port(), free_port());
    let dir = tmp("fire");
    let (_a, _rx_a) = start("stream", &dir.join("a"), "both", &path(pa, ""), &[]);
    std::thread::sleep(Duration::from_millis(800));
    let (mut b, rx_b) = start("stream", &dir.join("b"), "both", &path(pb, &add(pa)), &[]);
    std::thread::sleep(Duration::from_millis(1500));
    b.type_line("fire");
    let mut hello = 0;
    while hello < 20 {
        match rx_b.recv_timeout(Duration::from_secs(5)) {
            Ok(l) if l == "hello world" => hello += 1,
            Ok(_) => {}
            Err(_) => break,
        }
    }
    assert_eq!(hello, 20);
    let _ = std::fs::remove_dir_all(dir);
}
