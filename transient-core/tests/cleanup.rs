//! Compositions of remote calls and the cleanup of the endpoints they leave (the tests `checkChainOfThreeNodes`,
//! `checkReentrantDistributed`, `checkAlternativeOfTwoRunAtToTheSameNode` and `checkFiveSequentialCalls` of `AssertTests.hs`).
//!
//! Four nodes in the same process, each with its own port and closure table, talking over TCP. The same program runs in all of
//! them: it waits for the start signal (only the leader receives it; the others read it from the log), and the leader records the
//! result.

use std::sync::Arc;
use transient_core::*;

#[path = "common/nodes4.rs"]
mod nodes4;
use nodes4::*;

/// node1 -> node2 -> node3, composed monadically: like the reentrant one, without returning to the first node
#[test]
fn a_chain_of_three_nodes() {
    let starts: Starts = Arc::default();
    let s = starts.clone();
    let out = run_in_four_nodes(9801, move |nodes, out| {
        let (n1, n2, n3, s) = (nodes[1].clone(), nodes[2].clone(), nodes[3].clone(), s.clone());
        cdo! {
            [n1, n2, n3, out, s]
            let _go = go();
            let _t = track(s.clone());
            let r = run_at(n1.clone(), cdo! {
                [n2, n3]
                let a = local(lift(|| "HELLO".to_string()));
                run_at(n2.clone(), cdo! {
                    [n3, a]
                    let b = local(lift({ let a = a.clone(); move || (a.clone(), "WORLD".to_string()) }));
                    run_at(n3.clone(), local(lift({ let b = b.clone(); move || (b.clone(), "WORLD3".to_string()) })))
                })
            });
            on_all(lift({ let out = out.clone(); move || out.lock().unwrap().push(r.clone()) }))
        }
    });
    let expected = (("HELLO".to_string(), "WORLD".to_string()), "WORLD3".to_string());
    assert_eq!(wait_for(&out, 1), vec![expected]);
    assert_nothing_hangs(&starts);
}

/// node1 -> node2 -> node1 -> node2: the second visit of a node must not run the first one again
#[test]
fn a_reentrant_chain_comes_back_to_the_first_node() {
    let starts: Starts = Arc::default();
    let s = starts.clone();
    let out = run_in_four_nodes(9811, move |nodes, out| {
        let (n1, n2, s) = (nodes[1].clone(), nodes[2].clone(), s.clone());
        cdo! {
            [n1, n2, out, s]
            let _go = go();
            let _t = track(s.clone());
            let r = run_at(n1.clone(), cdo! {
                [n1, n2]
                let a = local(lift(|| "HELLO".to_string()));
                run_at(n2.clone(), cdo! {
                    [n1, n2, a]
                    let b = local(lift({ let a = a.clone(); move || (a.clone(), "WORLD".to_string()) }));
                    run_at(n1.clone(), cdo! {
                        [n2, b]
                        let c = local(lift({ let b = b.clone(); move || (b.clone(), "WORLD2".to_string()) }));
                        run_at(n2.clone(), cpure(c.clone()))
                    })
                })
            });
            on_all(lift({ let out = out.clone(); move || out.lock().unwrap().push(r.clone()) }))
        }
    });
    let expected = (("HELLO".to_string(), "WORLD".to_string()), "WORLD2".to_string());
    assert_eq!(wait_for(&out, 1), vec![expected]);
    assert_nothing_hangs(&starts);
}

/// five calls in sequence to the same node (the fifth one used to not come back)
#[test]
fn five_sequential_calls_all_come_back() {
    let starts: Starts = Arc::default();
    let s = starts.clone();
    let out = run_in_four_nodes(9821, move |nodes, out| {
        let (n1, s) = (nodes[1].clone(), s.clone());
        let call = |i: i64, n: Node| run_at(n, local(lift(move || i * 2)));
        cdo! {
            [n1, out, call, s]
            let _go = go();
            let _t = track(s.clone());
            let a = call(1, n1.clone());
            let b = call(2, n1.clone());
            let c = call(3, n1.clone());
            let d = call(4, n1.clone());
            let e = call(5, n1.clone());
            on_all(lift({ let out = out.clone(); move || out.lock().unwrap().push(vec![a, b, c, d, e]) }))
        }
    });
    assert_eq!(wait_for(&out, 1), vec![vec![2, 4, 6, 8, 10]]);
    assert_nothing_hangs(&starts);
}

/// a single call inside `collect(0)`: it ends only when the endpoints of the call have been cleaned, and nothing is left hanging
#[test]
fn a_single_run_at_in_collect_zero_answers() {
    let starts: Starts = Arc::default();
    let s = starts.clone();
    let out = run_in_four_nodes(9841, move |nodes, out| {
        let (n1, s) = (nodes[1].clone(), s.clone());
        cdo! {
            [n1, out, s]
            let _go = go();
            let _t = track(s.clone());
            let r = lift_cloud(|t| collect(0, t), run_at(n1.clone(), local(lift(|| "ONE".to_string()))));
            on_all(lift({ let out = out.clone(); move || out.lock().unwrap().push(r.clone()) }))
        }
    });
    assert_eq!(wait_for(&out, 1), vec![vec!["ONE".to_string()]]);
    assert_nothing_hangs(&starts);
}

/// the same with `collect(1)`: it ends when the answer arrives, without waiting for the cleanup
#[test]
fn a_single_run_at_in_collect_one_answers() {
    let out = run_in_four_nodes(9851, |nodes, out| {
        let n1 = nodes[1].clone();
        cdo! {
            [n1, out]
            let _go = go();
            let r = lift_cloud(|t| collect(1, t), run_at(n1.clone(), local(lift(|| "ONE".to_string()))));
            on_all(lift({ let out = out.clone(); move || out.lock().unwrap().push(r.clone()) }))
        }
    });
    assert_eq!(wait_for(&out, 1), vec![vec!["ONE".to_string()]]);
}

/// the alternative of two calls to the same node: each one has its own `wormhole` and answers with its value. `collect(0)` ends
/// only when the endpoints of both calls have been cleaned
#[test]
fn the_alternative_of_two_run_at_to_the_same_node_answers_both() {
    let starts: Starts = Arc::default();
    let s = starts.clone();
    let out = run_in_four_nodes(9831, move |nodes, out| {
        let (n1, s) = (nodes[1].clone(), s.clone());
        cdo! {
            [n1, out, s]
            let _go = go();
            let _t = track(s.clone());
            let r = lift_cloud(|t| collect(0, t), run_at(n1.clone(), local(lift(|| "ALTER".to_string()))) | run_at(n1.clone(), local(lift(|| "NATIVE".to_string()))));
            on_all(lift({ let out = out.clone(); move || out.lock().unwrap().push(r.clone()) }))
        }
    });
    let mut got = wait_for(&out, 1).pop().unwrap_or_default();
    got.sort();
    assert_eq!(got, vec!["ALTER".to_string(), "NATIVE".to_string()]);
    assert_nothing_hangs(&starts);
}
