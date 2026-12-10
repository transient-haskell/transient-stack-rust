//! `connect`: clusters of nodes that exchange their lists, as separate processes (`examples/connect_nodes.rs`). In every
//! case all the nodes must end up knowing all of them.

mod common;
use common::*;
use std::time::{Duration, Instant};

/// Starts `n` nodes and runs the connections: `(when in ms, node, node that it connects to)`. Then each node writes the
/// nodes that it knows.
fn all_know_all(name: &str, n: usize, connections: &[(u64, usize, usize)]) {
    let tmp = std::env::temp_dir().join(format!("transient-connect-{name}-{}", std::process::id()));
    let ports: Vec<u16> = (0..n).map(|_| free_port()).collect();
    let mut nodes: Vec<_> = ports
        .iter()
        .enumerate()
        .map(|(i, p)| start_args("connect_nodes", &tmp.join(format!("n{i}")), &["-p", &path(*p, "")]))
        .collect();
    for (_, rx) in &nodes {
        wait_line(rx, "Connected to port");
    }

    let t0 = Instant::now();
    for &(at, from, to) in connections {
        std::thread::sleep(Duration::from_millis(at).saturating_sub(t0.elapsed()));
        nodes[from].0.type_line(&format!("add/127.0.0.1/{}/y", ports[to]));
    }
    std::thread::sleep(Duration::from_secs(2));
    nodes.iter_mut().for_each(|(node, _)| node.type_line("dump"));

    let mut sorted = ports.clone();
    sorted.sort();
    let expected = format!("{sorted:?}\n").replace(' ', "");
    // `dump` takes 4 seconds
    std::thread::sleep(Duration::from_secs(6));
    let known: Vec<String> = (0..n).map(|i| std::fs::read_to_string(tmp.join(format!("n{i}/RESULT.txt"))).unwrap_or_default()).collect();
    assert_eq!(known, vec![expected; n]);

    let _ = std::fs::remove_dir_all(tmp);
}

#[test]
fn each_node_connects_to_the_previous_one() {
    all_know_all("chain", 4, &[(0, 1, 0), (1500, 2, 1), (3000, 3, 2)]);
}

#[test]
fn two_clusters_are_merged() {
    all_know_all("merge", 4, &[(0, 1, 0), (1500, 3, 2), (3000, 2, 0)]);
}

#[test]
fn three_nodes_connect_at_the_same_time() {
    all_know_all("simultaneous", 4, &[(0, 1, 0), (0, 2, 0), (0, 3, 0)]);
}

#[test]
fn a_node_that_served_a_connection_connects_to_another() {
    all_know_all("serve-then-connect", 3, &[(0, 2, 1), (1500, 1, 0)]);
}
