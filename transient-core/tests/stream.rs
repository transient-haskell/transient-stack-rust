//! The two programs of the README of Transient (`examples/stream.rs`): a stream from all the nodes of a cluster (`clustered`) and a
//! page where the server streams the Fibonacci numbers.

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

/// The link of the page: the server computes the numbers one per second, prints each one and, after waiting, sends it to the browser
#[test]
fn the_server_streams_the_fibonacci_numbers_one_per_second() {
    let port = free_port();
    let dir = tmp("fib");
    std::fs::create_dir_all(dir.join("static")).unwrap();
    let (_node, rx) = start("stream", &dir, "both", &path(port, ""), &[]);
    std::thread::sleep(Duration::from_millis(800));
    let t0 = std::time::Instant::now();
    let response = get(port, "fib/u", None, 5200);
    let numbers: Vec<i64> = response.split("\"fib\":").skip(1).map(|s| s.split('}').next().unwrap().parse().unwrap()).collect();
    assert_eq!(numbers, [0, 1, 1, 2, 3], "{response:?}");
    assert!(t0.elapsed() >= Duration::from_secs(5), "one number per second");
    let printed: Vec<String> = rx.try_iter().filter(|l| l.parse::<i64>().is_ok()).collect();
    assert!(printed.starts_with(&["0".to_string(), "1".to_string(), "1".to_string(), "2".to_string()]), "{printed:?}");
    let _ = std::fs::remove_dir_all(dir);
}
