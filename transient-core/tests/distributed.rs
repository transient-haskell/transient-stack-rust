//! The distributed tests of `AssertTests.hs` (Haskell), in four nodes of the same process. Each test has the name of the Haskell one
//! in its documentation, and the same program and the same asserted result. The other tests of that list are in:
//!
//! | Haskell test | Rust |
//! |---|---|
//! | `checkReentrantDistributed`, `checkChainOfThreeNodes`, `checkAlternativeOfTwoRunAtToTheSameNode`, `checkFiveSequentialCalls` | `cleanup.rs` |
//! | `checkParseSerial` | `parse.rs` (`the_applicative_in_serial_mode_sequences_the_parsers`, `a_chunk_can_cut_a_number_or_a_string`) |
//! | `checkKeyedMailbox` | `evar_mailbox.rs` (`m2_mailboxes_are_distinguished_by_type_and_by_key`) |
//! | `checkMapReduce` | not ported: Rust has no map-reduce |
//!
//! The operators that `Cloud` derives from its applicative in Haskell (`<>`, `+`, `*`) do not exist in Rust: the same
//! applicative is written with `clift2`.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use transient_core::*;

#[path = "common/nodes4.rs"]
mod nodes4;
use nodes4::*;

fn push<T: Clone + Send + Sync + 'static>(out: &Arc<std::sync::Mutex<Vec<T>>>, v: T) -> Cloud<()> {
    let out = out.clone();
    on_all(lift(move || out.lock().unwrap().push(v.clone())))
}

/// `wormhole`, `teleport`: composed by hand (`checkWormholeTeleportComposition`)
#[test]
fn check_wormhole_teleport_composition() {
    let out = run_in_four_nodes(9901, |nodes, out| {
        let (n0, n1) = (nodes[0].clone(), nodes[1].clone());
        cdo! {
            [n0, n1, out]
            let _go = go();
            let r = wormhole(n1.clone(), cdo! {
                [n0, n1]
                let _a = should_run_in(n0.clone());
                let r = local(lift(|| "HELLO".to_string()));
                let _t1 = teleport();
                let _b = should_run_in(n1.clone());
                let r2 = local(lift({ let r = r.clone(); move || (r.clone(), "WORLD".to_string()) }));
                let _t2 = teleport();
                let _c = should_run_in(n0.clone());
                conce(r2.clone())
            });
            push(&out, r)
        }
    });
    assert_eq!(wait_for(&out, 1), vec![("HELLO".to_string(), "WORLD".to_string())]);
}

/// the applicative of two `at_remote` in one `wormhole` (`checkApplicativeWithRemote`)
#[test]
fn check_applicative_with_remote() {
    let out = run_in_four_nodes(9911, |nodes, out| {
        let (n0, n1) = (nodes[0].clone(), nodes[1].clone());
        cdo! {
            [n0, n1, out]
            let _go = go();
            let r = wormhole(n1.clone(), {
                let remote_return = {
                    let (n0, n1) = (n0.clone(), n1.clone());
                    move |x: &'static str| {
                        let (n0, n1) = (n0.clone(), n1.clone());
                        cdo! {
                            [n0, n1]
                            let r = at_remote(cdo! { [n1] let _s = should_run_in(n1.clone()); local(lift(move || x.to_string())) });
                            let _s0 = should_run_in(n0.clone());
                            conce(r)
                        }
                    }
                };
                loggedc(clift2(|a: String, b: String| a + &b, remote_return("APPLI"), remote_return("CATIVE")))
            });
            push(&out, r)
        }
    });
    assert_eq!(wait_for(&out, 1), vec!["APPLICATIVE".to_string()]);
}

/// the alternative of two `at_remote` in one `wormhole`: both answers, once each (`checkAlternativesWithAtRemote`)
#[test]
fn check_alternatives_with_at_remote() {
    let out = run_in_four_nodes(9921, |nodes, out| {
        let n1 = nodes[1].clone();
        cdo! {
            [n1, out]
            let _go = go();
            let r = lift_cloud(|t| collect(0, t), wormhole(n1.clone(), {
                let remote_return = {
                    let n1 = n1.clone();
                    move |x: &'static str| {
                        let n1 = n1.clone();
                        at_remote(cdo! { [n1] let _s = should_run_in(n1.clone()); local(lift(move || x.to_string())) })
                    }
                };
                loggedc(remote_return("ALTER") | remote_return("NATIVE"))
            }));
            push(&out, r)
        }
    });
    let mut got = wait_for(&out, 1).pop().unwrap_or_default();
    got.sort();
    assert_eq!(got, vec!["ALTER".to_string(), "NATIVE".to_string()]);
}

/// a node that streams several results (`checkStreaming`; Haskell only prints the result, here it must be one of the two)
#[test]
fn check_streaming() {
    let out = run_in_four_nodes(9931, |nodes, out| {
        let n1 = nodes[1].clone();
        cdo! {
            [n1, out]
            let _go = go();
            let r = wormhole(n1.clone(), cdo! {
                [n1]
                let r = at_remote(cdo! {
                    [n1]
                    let _s = should_run_in(n1.clone());
                    local(threads(0, or(async_(|| "%STRE".to_string()), async_(|| "AMING".to_string()))))
                });
                conce(r)
            });
            push(&out, r)
        }
    });
    let got = wait_for(&out, 1);
    assert!(got.iter().all(|r| r == "%STRE" || r == "AMING") && !got.is_empty(), "{got:?}");
}

/// `empty` in the called node when it calls back to the caller (`checkEmptyInRemoteNodeWhenTheRemoteCallbackToTheCaller`)
#[test]
fn check_empty_in_remote_node_when_the_remote_callback_to_the_caller() {
    let out = run_in_four_nodes(9941, |nodes, out| {
        let (n1, n2) = (nodes[1].clone(), nodes[2].clone());
        cdo! {
            [n1, n2, out]
            let _go = go();
            let r = run_at(n1.clone(), cdo! {
                [n1, n2]
                let _a = should_run_in(n1.clone());
                run_at(n2.clone(), run_at(n1.clone(), cdo! { [n1] let _b = should_run_in(n1.clone()); cempty::<String>() })
                    | cdo! { [n2] let _c = should_run_in(n2.clone()); local(lift(|| "checkEmptyInRemoteNodeWhenTheRemoteCallbackToTheCaller".to_string())) })
            });
            push(&out, r)
        }
    });
    assert_eq!(wait_for(&out, 1), vec!["checkEmptyInRemoteNodeWhenTheRemoteCallbackToTheCaller".to_string()]);
}

/// the alternative of two `run_at` to different nodes (`checkAlternativeDistributed`)
#[test]
fn check_alternative_distributed() {
    let out = run_in_four_nodes(9951, |nodes, out| {
        let (n1, n2) = (nodes[1].clone(), nodes[2].clone());
        cdo! {
            [n1, n2, out]
            let _go = go();
            let r = lift_cloud(|t| collect(0, t), run_at(n1.clone(), cdo! { [n1] let _s = should_run_in(n1.clone()); local(lift(|| "hello".to_string())) })
                | run_at(n2.clone(), cdo! { [n2] let _s = should_run_in(n2.clone()); local(lift(|| "world".to_string())) }));
            push(&out, r)
        }
    });
    let mut got = wait_for(&out, 1).pop().unwrap_or_default();
    got.sort();
    assert_eq!(got, vec!["hello".to_string(), "world".to_string()]);
}

/// the same calls with the applicative (`checkApplicativeDistributed`)
#[test]
fn check_applicative_distributed() {
    let out = run_in_four_nodes(9961, |nodes, out| {
        let (n1, n2) = (nodes[1].clone(), nodes[2].clone());
        cdo! {
            [n1, n2, out]
            let _go = go();
            let r = loggedc(clift2(
                |a: String, b: String| a + &b,
                run_at(n1.clone(), cdo! { [n1] let _s = should_run_in(n1.clone()); local(lift(|| "HELLO ".to_string())) }),
                run_at(n2.clone(), cdo! { [n2] let _s = should_run_in(n2.clone()); local(lift(|| "WORLD ".to_string())) }),
            ));
            push(&out, r)
        }
    });
    assert_eq!(wait_for(&out, 1), vec!["HELLO WORLD ".to_string()]);
}

/// and monadically (`checkMonadicDistributed`)
#[test]
fn check_monadic_distributed() {
    let out = run_in_four_nodes(9971, |nodes, out| {
        let (n1, n2) = (nodes[1].clone(), nodes[2].clone());
        cdo! {
            [n1, n2, out]
            let _go = go();
            let r = run_at(n1.clone(), cdo! {
                [n1, n2]
                let _a = should_run_in(n1.clone());
                let r = local(lift(|| "HELLO".to_string()));
                run_at(n2.clone(), cdo! { [n2, r] let _b = should_run_in(n2.clone()); conce(format!("{r}WORLD")) })
            });
            push(&out, r)
        }
    });
    assert_eq!(wait_for(&out, 1), vec!["HELLOWORLD".to_string()]);
}

/// variables that are not serialized, in the stack of a called node, survive successive invocations
/// (`checkNonSerializableMutableVariables`)
#[test]
fn check_non_serializable_mutable_variables() {
    let out = run_in_four_nodes(9981, |nodes, out| {
        let (n1, n2) = (nodes[1].clone(), nodes[2].clone());
        cdo! {
            [n1, n2, out]
            let _go = go();
            let r = run_at(n1.clone(), cdo! {
                [n2]
                let h = local(lift(|| "HELLO".to_string()));
                let rf = on_all(lift(|| Arc::new(AtomicI64::new(0))));
                let r = run_at(n2.clone(), cdo! {
                    [rf, h]
                    let _w = on_all(lift({ let rf = rf.clone(); move || rf.store(1, Ordering::SeqCst) }));
                    local(lift({ let h = h.clone(); move || (h.clone(), "WORLD".to_string()) }))
                });
                run_at(n2.clone(), cdo! {
                    [rf, r]
                    let i = on_all(lift({ let rf = rf.clone(); move || rf.load(Ordering::SeqCst) }));
                    local(lift({ let r = r.clone(); move || (r.clone(), "WORLD".to_string(), i) }))
                })
            });
            push(&out, r)
        }
    });
    let expected = (("HELLO".to_string(), "WORLD".to_string()), "WORLD".to_string(), 1i64);
    assert_eq!(wait_for(&out, 1), vec![expected]);
}

// ---- the applicative with any number of remote terms
//
// `term` calls a node and answers after a delay. The first term is the slowest one, so the results arrive in the reverse order of
// the terms: the value has to be the same, whichever term finishes last.

fn term(n: Node, i: i64, delay_ms: u64) -> Cloud<i64> {
    run_at(n.clone(), cdo! {
        [n]
        let _s = should_run_in(n.clone());
        local(lift(move || {
            std::thread::sleep(Duration::from_millis(delay_ms));
            i
        }))
    })
}

/// the value of an applicative is the same in every node: each node answers the value that it got
fn same_in_every_node(nodes: Vec<Node>, r: Vec<i64>) -> Cloud<Vec<Vec<i64>>> {
    let call = |n: Node, r: Vec<i64>| run_at(n, local(lift(move || r.clone())));
    cdo! {
        [nodes, r, call]
        let a = call(nodes[1].clone(), r.clone());
        let b = call(nodes[2].clone(), r.clone());
        let c = call(nodes[3].clone(), r.clone());
        conce(vec![a, b, c])
    }
}

/// three terms, in reverse order of termination (`checkApplicativeThreeTerms`)
#[test]
fn check_applicative_three_terms() {
    let out = run_in_four_nodes(9991, |nodes, out| {
        let (n1, n2, n3) = (nodes[1].clone(), nodes[2].clone(), nodes[3].clone());
        cdo! {
            [nodes, n1, n2, n3, out]
            let _go = go();
            let r = clift2(|(a, b): (i64, i64), c: i64| vec![a, b, c], cpair(term(n1.clone(), 1, 1500), term(n2.clone(), 2, 800)), term(n3.clone(), 3, 100));
            let rs = same_in_every_node(nodes.clone(), r.clone());
            push(&out, (r, rs))
        }
    });
    let r = vec![1, 2, 3];
    assert_eq!(wait_for(&out, 1), vec![(r.clone(), vec![r.clone(), r.clone(), r])]);
}

/// four terms, one node called twice (`checkApplicativeFourTerms`)
#[test]
fn check_applicative_four_terms() {
    let out = run_in_four_nodes(10001, |nodes, out| {
        let (n1, n2, n3) = (nodes[1].clone(), nodes[2].clone(), nodes[3].clone());
        cdo! {
            [n1, n2, n3, out]
            let _go = go();
            let r = clift2(
                |((a, b), c): ((i64, i64), i64), d: i64| vec![a, b, c, d],
                clift2(|(a, b): (i64, i64), c: i64| ((a, b), c), cpair(term(n1.clone(), 1, 2000), term(n2.clone(), 2, 1200)), term(n3.clone(), 3, 400)),
                term(n1.clone(), 4, 100),
            );
            push(&out, r)
        }
    });
    assert_eq!(wait_for(&out, 1), vec![vec![1, 2, 3, 4]]);
}

/// the applicative nested on the right (`checkApplicativeNestedRight`)
#[test]
fn check_applicative_nested_right() {
    let out = run_in_four_nodes(10011, |nodes, out| {
        let (n1, n2, n3) = (nodes[1].clone(), nodes[2].clone(), nodes[3].clone());
        cdo! {
            [n1, n2, n3, out]
            let _go = go();
            let r = clift2(|a: i64, (b, c): (i64, i64)| vec![a, b, c], term(n1.clone(), 1, 1500), cpair(term(n2.clone(), 2, 800), term(n3.clone(), 3, 100)));
            push(&out, r)
        }
    });
    assert_eq!(wait_for(&out, 1), vec![vec![1, 2, 3]]);
}

/// two applicatives in sequence (`checkApplicativeTwice`)
#[test]
fn check_applicative_twice() {
    let out = run_in_four_nodes(10021, |nodes, out| {
        let (n1, n2, n3) = (nodes[1].clone(), nodes[2].clone(), nodes[3].clone());
        cdo! {
            [n1, n2, n3, out]
            let _go = go();
            let x = clift2(|a: i64, b: i64| vec![a, b], term(n1.clone(), 1, 1200), term(n2.clone(), 2, 300));
            let y = clift2(|a: i64, b: i64| vec![a, b], term(n3.clone(), 3, 1200), term(n1.clone(), 4, 300));
            push(&out, [x, y].concat())
        }
    });
    assert_eq!(wait_for(&out, 1), vec![vec![1, 2, 3, 4]]);
}

/// `<>` derived from the applicative (`checkSemigroupDerived`)
#[test]
fn check_semigroup_derived() {
    let out = run_in_four_nodes(10031, |nodes, out| {
        let (n1, n2, n3) = (nodes[1].clone(), nodes[2].clone(), nodes[3].clone());
        let mono = |c: Cloud<i64>| clift2(|a: i64, _: ()| vec![a], c, conce(()));
        cdo! {
            [n1, n2, n3, out, mono]
            let _go = go();
            let r = clift2(
                |mut a: Vec<i64>, b: Vec<i64>| { a.extend(b); a },
                clift2(|mut a: Vec<i64>, b: Vec<i64>| { a.extend(b); a }, mono(term(n1.clone(), 1, 1500)), mono(term(n2.clone(), 2, 800))),
                mono(term(n3.clone(), 3, 100)),
            );
            push(&out, r)
        }
    });
    assert_eq!(wait_for(&out, 1), vec![vec![1, 2, 3]]);
}

/// `+` and `*` derived from the applicative (`checkNumDerived`): `t1 + (t2 * t3)`
#[test]
fn check_num_derived() {
    let out = run_in_four_nodes(10041, |nodes, out| {
        let (n1, n2, n3) = (nodes[1].clone(), nodes[2].clone(), nodes[3].clone());
        cdo! {
            [n1, n2, n3, out]
            let _go = go();
            let r = clift2(|a: i64, b: i64| a + b, term(n1.clone(), 1, 1500), clift2(|b: i64, c: i64| b * c, term(n2.clone(), 2, 800), term(n3.clone(), 3, 100)));
            push(&out, r)
        }
    });
    assert_eq!(wait_for(&out, 1), vec![7]);
}

/// a new binary operator, written once for any applicative (`checkNewOperator`): in Rust, a generic function over `clift2`
#[test]
fn check_new_operator() {
    fn plus<A: Clone + Send + Sync + 'static>(x: Cloud<Vec<A>>, y: Cloud<Vec<A>>) -> Cloud<Vec<A>> {
        clift2(|mut a: Vec<A>, b: Vec<A>| { a.extend(b); a }, x, y)
    }
    let out = run_in_four_nodes(10051, |nodes, out| {
        let (n1, n2, n3) = (nodes[1].clone(), nodes[2].clone(), nodes[3].clone());
        let one = |c: Cloud<i64>| clift2(|a: i64, _: ()| vec![a], c, conce(()));
        cdo! {
            [n1, n2, n3, out, one]
            let _go = go();
            let r = plus(plus(one(term(n1.clone(), 1, 1500)), one(term(n2.clone(), 2, 800))), one(term(n3.clone(), 3, 100)));
            push(&out, r)
        }
    });
    assert_eq!(wait_for(&out, 1), vec![vec![1, 2, 3]]);
}

/// a node that is executing a call from another node calls itself with `run_at`: the body is executed, the value arrives, and the
/// answer of the outer call still goes to its caller (`checkRunAtSelfInCalledNode`)
#[test]
fn check_run_at_self_in_called_node() {
    let out = run_in_four_nodes(10061, |nodes, out| {
        let n1 = nodes[1].clone();
        cdo! {
            [n1, out]
            let _go = go();
            let r = run_at(n1.clone(), cdo! {
                []
                let me = local(get_my_node());
                let a = run_at(me.clone(), local(lift(|| 5i64)));
                let b = run_at(me.clone(), local(lift(|| 6i64)));
                conce((a, b))
            });
            push(&out, r)
        }
    });
    assert_eq!(wait_for(&out, 1), vec![(5, 6)]);
}

/// what `reduce` does to tell the end to every node: a called node calls all the nodes, itself included, with a chain of `|` and
/// does not answer. Every node has to execute its call once (`checkOnNodesFromCalledNode`)
#[test]
fn check_on_nodes_from_called_node() {
    let marks: Vec<Arc<AtomicI64>> = (0..4).map(|_| Arc::default()).collect();
    let ms = marks.clone();
    let out = run_in_four_nodes(10071, move |nodes, out| {
        let (n1, ms) = (nodes[1].clone(), ms.clone());
        let base = nodes[0].port;
        let calls = nodes.iter().rev().fold(cempty::<()>(), |rest, n| {
            let c = ms[(n.port - base) as usize].clone();
            run_at(n.clone(), local(lift(move || { c.fetch_add(1, Ordering::SeqCst); }))) | rest
        });
        cdo! {
            [n1, out, calls]
            let _go = go();
            let _x = run_at(n1.clone(), cdo! { [calls] let _c = calls.clone(); cempty::<()>() }) | conce(());
            push(&out, ())
        }
    });
    wait_for(&out, 1);
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(marks.iter().map(|m| m.load(Ordering::SeqCst)).collect::<Vec<_>>(), vec![1, 1, 1, 1]);
}

/// `testFinishInRemote`: a `collect(5)` over a stream that the called node produces. When the caller has its five results it does not
/// need more, and the called node must stop producing (the `kill` of `notify_called_node`). The call that follows still works.
/// Haskell only prints the results of `for [1..10]`, which ends at once; here the producer is slow and counts what it produces, to
/// see that it stops
/// A slow producer of 1..=100, one item every 30 ms, counted in `produced`. The wait is in the `io` of `parallel`, the place where
/// a step may block without holding a worker of the scheduler.
fn slow_items(produced: Arc<AtomicI64>) -> Trans<i64> {
    let next = Arc::new(AtomicI64::new(0));
    parallel(move || {
        let i = next.fetch_add(1, Ordering::SeqCst) + 1;
        if i > 100 {
            return StreamData::Done;
        }
        std::thread::sleep(Duration::from_millis(30));
        produced.fetch_add(1, Ordering::SeqCst);
        StreamData::More(i)
    })
    .map(|s| match s {
        StreamData::More(i) | StreamData::Last(i) => i,
        StreamData::Done => unreachable!(),
    })
}

#[test]
fn test_finish_in_remote() {
    let produced = Arc::new(AtomicI64::new(0));
    let p = produced.clone();
    let starts: Starts = Arc::default();
    let s = starts.clone();
    let out = run_in_four_nodes(10081, move |nodes, out| {
        let (n1, p, s) = (nodes[1].clone(), p.clone(), s.clone());
        cdo! {
            [n1, out, p, s]
            let _go = go();
            let _t = track(s.clone());
            let r = lift_cloud(|t| collect(5, t), run_at(n1.clone(), local(slow_items(p.clone()))));
            let back = run_at(n1.clone(), local(lift(|| "BACK".to_string())));
            push(&out, (r.len(), back))
        }
    });
    assert_eq!(wait_for(&out, 1), vec![(5, "BACK".to_string())]);
    std::thread::sleep(Duration::from_millis(1000));
    let (c1, c2) = (produced.load(Ordering::SeqCst), {
        std::thread::sleep(Duration::from_millis(500));
        produced.load(Ordering::SeqCst)
    });
    assert!(c1 < 50, "the called node went on producing: {c1} of 100");
    assert_eq!(c1, c2, "the called node was still producing after the caller had its results");
    assert_nothing_hangs(&starts);
}

/// the kill goes through a chain: the caller calls node 1, which calls node 2, which produces the stream. When the caller has its
/// five results, node 1 has nothing left under its endpoint and kills in turn what hangs from the endpoint of node 2
#[test]
fn the_kill_goes_through_a_chain_of_calls() {
    let produced = Arc::new(AtomicI64::new(0));
    let p = produced.clone();
    let starts: Starts = Arc::default();
    let s = starts.clone();
    let out = run_in_four_nodes(10091, move |nodes, out| {
        let (n1, n2, p, s) = (nodes[1].clone(), nodes[2].clone(), p.clone(), s.clone());
        cdo! {
            [n1, n2, out, p, s]
            let _go = go();
            let _t = track(s.clone());
            let r = lift_cloud(|t| collect(5, t), run_at(n1.clone(), run_at(n2.clone(), local(slow_items(p.clone())))));
            push(&out, r.len())
        }
    });
    assert_eq!(wait_for(&out, 1), vec![5]);
    std::thread::sleep(Duration::from_millis(1000));
    let (c1, c2) = (produced.load(Ordering::SeqCst), {
        std::thread::sleep(Duration::from_millis(500));
        produced.load(Ordering::SeqCst)
    });
    assert!(c1 < 50, "node 2 went on producing: {c1} of 100");
    assert_eq!(c1, c2, "node 2 was still producing after the caller had its results");
    assert_nothing_hangs(&starts);
}

/// Concurrent visits of the same call (`for_` + `run_at`): they share the endpoint of the caller. Every answer arrives, the
/// subscription is removed with the last final message (so a `collect` of all of them ends) and nothing is left hanging
#[test]
fn concurrent_visits_of_a_call_get_every_answer() {
    let starts: Starts = Arc::default();
    let s = starts.clone();
    let out = run_in_four_nodes(10101, move |nodes, out| {
        let (n1, s) = (nodes[1].clone(), s.clone());
        cdo! {
            [n1, out, s]
            let _go = go();
            let _t = track(s.clone());
            let r = lift_cloud(
                |t| collect(0, t),
                cdo! {
                    [n1]
                    let i = local(for_((1..=20i64).collect::<Vec<_>>()));
                    run_at(n1.clone(), local(lift(move || i * 10)))
                },
            );
            push(&out, {
                let mut r = r.clone();
                r.sort();
                r
            })
        }
    });
    assert_eq!(wait_for(&out, 1), vec![(1..=20i64).map(|i| i * 10).collect::<Vec<_>>()]);
    assert_nothing_hangs(&starts);
}

/// Three nodes run the same program. Each one has a stream of its own (two items); after `sync_nodes` the rest of the program
/// runs in all three nodes for every item of every stream: each node ends with the streams of all of them together
#[test]
fn sync_makes_every_node_get_all_the_streams() {
    let base = 10201u16;
    let nodes: Vec<Node> = (0..3).map(|i| create_node("127.0.0.1", base + i)).collect();
    let out: Arc<std::sync::Mutex<Vec<(u16, i64)>>> = Arc::default();
    for n in nodes.iter().rev() {
        let (peers, out) = (nodes.clone(), out.clone());
        let program = cdo! {
            [peers, out]
            let me = on_all(get_my_node());
            let _start = local(get_mailbox_key::<String, String>(format!("start-{}", me.port)));
            let x = local(for_(vec![me.port as i64 * 10 + 1, me.port as i64 * 10 + 2]));
            let _s = sync_nodes(peers.clone());
            let here = on_all(get_my_node());
            push(&out, (here.port, x))
        };
        init_web_app(n.clone(), program).run(&mut Ctx::new());
    }
    std::thread::sleep(Duration::from_millis(300));
    for n in &nodes {
        put_mailbox_key(format!("start-{}", n.port), "go".to_string());
    }
    let got = wait_for(&out, 18);
    for n in &nodes {
        let mut items: Vec<i64> = got.iter().filter(|(p, _)| *p == n.port).map(|(_, x)| *x).collect();
        items.sort();
        let expected: Vec<i64> = nodes.iter().flat_map(|m| [m.port as i64 * 10 + 1, m.port as i64 * 10 + 2]).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
        assert_eq!(items, expected, "node {} got {:?} of {:?}", n.port, items, got);
    }
    assert_eq!(got.len(), 18, "{got:?}");
}

/// Two peers and three workers, announced at runtime: two to the first peer and one to the second. Each peer ends with its own
/// aggregate and with the one of the other: the results of the three workers
#[test]
fn federated_peers_get_the_results_of_all_the_workers() {
    let base = 10301u16;
    let nodes: Vec<Node> = (0..5).map(|i| create_node("127.0.0.1", base + i)).collect();
    let (peers, workers) = (nodes[..2].to_vec(), nodes[2..].to_vec());
    let out: Arc<std::sync::Mutex<Vec<(u16, Vec<i64>)>>> = Arc::default();
    for n in nodes.iter().rev() {
        let (ps, out) = (peers.clone(), out.clone());
        let work = cdo! { let me = on_all(get_my_node()); local(lift(move || me.port as i64 * 10)) };
        let program = cdo! {
            [ps, out, work]
            let me = on_all(get_my_node());
            let _start = local(get_mailbox_key::<String, String>(format!("start-{}", me.port)));
            let r = federated(ps.clone(), 1_500_000, work.clone());
            let here = on_all(get_my_node());
            push(&out, (here.port, { let mut r = r.clone(); r.sort(); r }))
        };
        init_web_app(n.clone(), program).run(&mut Ctx::new());
    }
    std::thread::sleep(Duration::from_millis(300));
    for p in &peers {
        put_mailbox_key(format!("start-{}", p.port), "go".to_string());
    }
    std::thread::sleep(Duration::from_millis(300));
    // the workers announce themselves, when the peers are already collecting
    put_mailbox_key(format!("workers-{}", peers[0].port), workers[0].clone());
    put_mailbox_key(format!("workers-{}", peers[0].port), workers[1].clone());
    put_mailbox_key(format!("workers-{}", peers[1].port), workers[2].clone());
    let got = {
        let t0 = std::time::Instant::now();
        while out.lock().unwrap().iter().filter(|(p, _)| peers.iter().any(|n| n.port == *p)).count() < 4 && t0.elapsed() < Duration::from_secs(15) {
            std::thread::sleep(Duration::from_millis(50));
        }
        out.lock().unwrap().clone()
    };
    let per_peer = |p: u16| { let mut v: Vec<Vec<i64>> = got.iter().filter(|(q, _)| *q == p).map(|(_, r)| r.clone()).collect(); v.sort(); v };
    // a worker that is called inside the collection replays the path to it and stops there: it does not go on with the program
    std::thread::sleep(Duration::from_millis(500));
    let got = out.lock().unwrap().clone();
    assert!(got.iter().all(|(p, _)| peers.iter().any(|n| n.port == *p)), "a worker went on after the collection: {got:?}");
    // the aggregate of each peer (its own workers) arrives at the two peers
    let expected = vec![vec![103030, 103040], vec![103050]];
    assert_eq!(per_peer(peers[0].port), expected, "{got:?}");
    assert_eq!(per_peer(peers[1].port), expected, "{got:?}");
}

/// Successive `collectc` that call other nodes: each round gets the results of all its calls. The calls of a collect start at
/// the root of the called node: the closure where the previous round left the dialogue is gone when the finish of that round
/// arrives, which is concurrent with the next round.
#[test]
fn successive_collectc_rounds_get_all_their_results() {
    let base = 10601u16;
    let nodes: Vec<Node> = (0..3).map(|i| create_node("127.0.0.1", base + i)).collect();
    let (peer, w1, w2) = (nodes[0].clone(), nodes[1].clone(), nodes[2].clone());
    let call = |w: Node| run_at(w, cdo! { let m = on_all(get_my_node()); local(lift(move || m.port as i64)) });
    let out: Arc<std::sync::Mutex<Vec<(usize, Vec<i64>)>>> = Arc::default();
    for n in nodes.iter().rev() {
        let (out, w1, w2) = (out.clone(), w1.clone(), w2.clone());
        let program = cdo! {
            [out, w1, w2, call]
            let me = on_all(get_my_node());
            let _start = local(get_mailbox_key::<String, String>(format!("start-{}", me.port)));
            let r1 = collectc(0, 1_500_000, call(w1.clone()) | call(w2.clone()));
            let _a = local(lift({ let (out, r1, me) = (out.clone(), r1.clone(), me.clone()); move || if me.port == base { out.lock().unwrap().push((1, r1.clone())) } }));
            let r2 = collectc(0, 1_500_000, call(w1.clone()) | call(w2.clone()));
            let _b = local(lift({ let (out, r2, me) = (out.clone(), r2.clone(), me.clone()); move || if me.port == base { out.lock().unwrap().push((2, r2.clone())) } }));
            let r3 = collectc(0, 1_500_000, call(w1.clone()) | call(w2.clone()));
            local(lift({ let (out, r3, me) = (out.clone(), r3.clone(), me.clone()); move || if me.port == base { out.lock().unwrap().push((3, r3.clone())) } }))
        };
        init_web_app(n.clone(), program).run(&mut Ctx::new());
    }
    std::thread::sleep(Duration::from_millis(300));
    put_mailbox_key(format!("start-{}", peer.port), "go".to_string());
    let t0 = std::time::Instant::now();
    while out.lock().unwrap().len() < 3 && t0.elapsed() < Duration::from_secs(15) {
        std::thread::sleep(Duration::from_millis(100));
    }
    let got = out.lock().unwrap().clone();
    assert_eq!(got.len(), 3, "{got:?}");
    for (round, mut rs) in got {
        rs.sort();
        assert_eq!(rs, vec![10602, 10603], "round {round}");
    }
}

/// `mclustered`: the results of all the nodes (this one included) are joined with `mappend` once all of them have answered
#[test]
fn mclustered_joins_the_results_of_all_the_nodes() {
    let base = 10701u16;
    let nodes: Vec<Node> = (0..3).map(|i| create_node("127.0.0.1", base + i)).collect();
    let out: Arc<std::sync::Mutex<Vec<Vec<i64>>>> = Arc::default();
    for n in nodes.iter().rev() {
        let (others, out) = (nodes.clone(), out.clone());
        let program = cdo! {
            [others, out]
            let me = on_all(get_my_node());
            let _start = local(get_mailbox_key::<String, String>(format!("start-{}", me.port)));
            let _n = local(add_nodes(others.clone()));
            let r = mclustered(cdo! { let m = on_all(get_my_node()); local(lift(move || vec![m.port as i64])) });
            push(&out, { let mut r = r.clone(); r.sort(); r })
        };
        init_web_app(n.clone(), program).run(&mut Ctx::new());
    }
    std::thread::sleep(Duration::from_millis(300));
    put_mailbox_key(format!("start-{}", base), "go".to_string());
    assert_eq!(wait_for(&out, 1), vec![vec![10701, 10702, 10703]]);
}

/// `fold_nodes`: the results of all the known nodes put together with the operator, here the sum of an applicative
#[test]
fn fold_nodes_combines_the_results_of_all_the_nodes() {
    let base = 10751u16;
    let nodes: Vec<Node> = (0..3).map(|i| create_node("127.0.0.1", base + i)).collect();
    let out: Arc<std::sync::Mutex<Vec<i64>>> = Arc::default();
    for n in nodes.iter().rev() {
        let (others, out) = (nodes.clone(), out.clone());
        let program = cdo! {
            [others, out]
            let me = on_all(get_my_node());
            let _start = local(get_mailbox_key::<String, String>(format!("start-{}", me.port)));
            let _n = local(add_nodes(others.clone()));
            let r = fold_nodes(|a, b| clift2(|a: i64, b: i64| a + b, a, b), conce(0i64),
                               cdo! { let m = on_all(get_my_node()); local(lift(move || m.port as i64)) });
            push(&out, r)
        };
        init_web_app(n.clone(), program).run(&mut Ctx::new());
    }
    std::thread::sleep(Duration::from_millis(300));
    put_mailbox_key(format!("start-{}", base), "go".to_string());
    assert_eq!(wait_for(&out, 1), vec![10751 + 10752 + 10753]);
}

/// A chain of nodes: each one knows the next one, and the last one knows nobody. The crawl from the first one has to discover the
/// rest through the nodes it knows
fn chain_net(base: u16, count: u16, program: impl Fn(Vec<Node>, Arc<std::sync::Mutex<Vec<Vec<i64>>>>) -> Cloud<()>) -> Vec<Vec<i64>> {
    net(base, count, |i, nodes| nodes.get(i + 1).cloned().into_iter().collect(), program)
}

/// `count` nodes, each one knowing the nodes that `knows` says. The program starts in the first one
fn net(base: u16, count: u16, knows: impl Fn(usize, &[Node]) -> Vec<Node>, program: impl Fn(Vec<Node>, Arc<std::sync::Mutex<Vec<Vec<i64>>>>) -> Cloud<()>) -> Vec<Vec<i64>> {
    let nodes: Vec<Node> = (0..count).map(|i| create_node("127.0.0.1", base + i)).collect();
    let out: Arc<std::sync::Mutex<Vec<Vec<i64>>>> = Arc::default();
    for (i, n) in nodes.iter().enumerate().rev() {
        let prog = program(knows(i, &nodes), out.clone());
        let me = n.clone();
        init_web_app(me, prog).run(&mut Ctx::new());
    }
    std::thread::sleep(Duration::from_millis(300));
    put_mailbox_key(format!("start-{base}"), "go".to_string());
    wait_for(&out, 1)
}

fn port_of_the_node() -> Cloud<Vec<i64>> {
    cdo! { let m = on_all(get_my_node()); local(lift(move || vec![m.port as i64])) }
}

/// `explore_net`: the results of every node that can be discovered, joined with `mappend`. The first node knows the second one
/// only, and the second one knows nobody
#[test]
fn explore_net_discovers_the_nodes_it_does_not_know() {
    let got = chain_net(10801, 2, move |neighbours, out| {
        cdo! {
            [neighbours, out]
            let _n = local(add_nodes(neighbours.clone()));
            let me = on_all(get_my_node());
            let _start = local(get_mailbox_key::<String, String>(format!("start-{}", me.port)));
            let r = explore_net(port_of_the_node());
            push(&out, { let mut r = r.clone(); r.sort(); r })
        }
    });
    assert_eq!(got, vec![vec![10801, 10802]]);
}

/// A crawl through two hops (the first node knows the second one, which knows the third one): each level of the crawl is an
/// applicative whose term is a remote call that runs another applicative with a remote call.
#[test]
fn explore_net_discovers_the_nodes_through_the_nodes() {
    let got = chain_net(10821, 3, move |neighbours, out| {
        cdo! {
            [neighbours, out]
            let _n = local(add_nodes(neighbours.clone()));
            let me = on_all(get_my_node());
            let _start = local(get_mailbox_key::<String, String>(format!("start-{}", me.port)));
            let r = explore_net(port_of_the_node());
            push(&out, { let mut r = r.clone(); r.sort(); r })
        }
    });
    assert_eq!(got, vec![vec![10821, 10822, 10823]]);
}

/// `explore_net_until`: only the first result of the crawl is given
#[test]
fn explore_net_until_gives_only_the_first_result() {
    let base = 10811u16;
    let got = chain_net(base, 3, move |neighbours, out| {
        cdo! {
            [neighbours, out]
            let _n = local(add_nodes(neighbours.clone()));
            let me = on_all(get_my_node());
            let _start = local(get_mailbox_key::<String, String>(format!("start-{}", me.port)));
            let r = explore_net_until(port_of_the_node());
            push(&out, r.clone())
        }
    });
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].len(), 1, "{got:?}");
}

/// An applicative whose term is a remote call that runs another applicative with a second remote call in its right term:
/// `a <*> runAt n1 (b <*> (runAt n2 c <*> pure))`. In the replay of the log in the first node the call to the second one
/// left the thread in `Remote` mode, and the second term of the inner applicative never ran (or its result was silenced)
#[test]
fn applicative_with_a_nested_applicative_over_two_hops() {
    let base = 10971u16;
    let got = chain_net(base, 3, move |neighbours, out| {
        let (n1, n2) = (create_node("127.0.0.1", base + 1), create_node("127.0.0.1", base + 2));
        let cat = |mut a: Vec<i64>, b: Vec<i64>| { a.extend(b); a };
        let work = clift2(cat, port_of_the_node(), run_at(n1, clift2(cat, port_of_the_node(), clift2(cat, run_at(n2, port_of_the_node()), conce(vec![])))));
        cdo! {
            [neighbours, out, work]
            let _n = local(add_nodes(neighbours.clone()));
            let me = on_all(get_my_node());
            let _start = local(get_mailbox_key::<String, String>(format!("start-{}", me.port)));
            let r = work.clone();
            push(&out, { let mut r = r.clone(); r.sort(); r })
        }
    });
    assert_eq!(got, vec![vec![10971, 10972, 10973]]);
}


/// The remote call is the first term of the inner applicative and the second one is local with its own log:
/// `a <*> runAt n1 (runAt n2 c <*> b)`. The replay of the first term in the first node leaves its tokens in the buffer of the log,
/// and the second term has to read its value after them: it came out as the value of the first node
#[test]
fn applicative_whose_first_term_is_a_remote_call_in_a_nested_applicative() {
    let base = 11011u16;
    let got = chain_net(base, 3, move |neighbours, out| {
        let (n1, n2) = (create_node("127.0.0.1", base + 1), create_node("127.0.0.1", base + 2));
        let add = |a: Vec<i64>, b: Vec<i64>| vec![a[0] + b[0]];
        let work = clift2(add, run_at(n1, clift2(add, run_at(n2, port_of_the_node()), port_of_the_node())), port_of_the_node());
        cdo! {
            [neighbours, out, work]
            let _n = local(add_nodes(neighbours.clone()));
            let me = on_all(get_my_node());
            let _start = local(get_mailbox_key::<String, String>(format!("start-{}", me.port)));
            let r = work.clone();
            push(&out, r.clone())
        }
    });
    assert_eq!(got, vec![vec![3 * base as i64 + 3]]);
}

/// The program of the tests of the crawl: the node adds the nodes that it knows, waits for the start and gives `crawl` to `push`
fn crawl_program(neighbours: Vec<Node>, out: Arc<std::sync::Mutex<Vec<Vec<i64>>>>, crawl: impl Fn() -> Cloud<Vec<i64>> + Clone + Send + Sync + 'static) -> Cloud<()> {
    cdo! {
        [neighbours, out, crawl]
        let _n = local(add_nodes(neighbours.clone()));
        let me = on_all(get_my_node());
        let _start = local(get_mailbox_key::<String, String>(format!("start-{}", me.port)));
        let r = crawl();
        push(&out, { let mut r = r.clone(); r.sort(); r })
    }
}

/// A crawl through more than three nodes: a chain of six, each one knows the next one only
#[test]
fn explore_net_crosses_a_chain_of_six_nodes() {
    let got = chain_net(11001, 6, |neighbours, out| crawl_program(neighbours, out, || explore_net(port_of_the_node())));
    assert_eq!(got, vec![(11001..=11006).collect::<Vec<i64>>()]);
}

/// A ring: the last node knows the first one. A node is never visited twice, so every port comes out once
#[test]
fn explore_net_visits_each_node_of_a_ring_once() {
    let got = net(11021, 4, |i, nodes| vec![nodes[(i + 1) % nodes.len()].clone()], |neighbours, out| crawl_program(neighbours, out, || explore_net(port_of_the_node())));
    assert_eq!(got, vec![vec![11021, 11022, 11023, 11024]]);
}

/// `fold_net` with an operator of its own, not `mappend` nor `|`: the sum of the ports of a chain of four nodes
#[test]
fn fold_net_with_an_operator_of_its_own() {
    let got = chain_net(11041, 4, |neighbours, out| {
        crawl_program(neighbours, out, || {
            let port = cdo! { let m = on_all(get_my_node()); local(lift(move || m.port as i64)) };
            cdo! {
                [port]
                let total = fold_net(|a, b| clift2(|a: i64, b: i64| a + b, a, b), conce(0i64), port.clone());
                conce(vec![total])
            }
        })
    });
    assert_eq!(got, vec![vec![11041 + 11042 + 11043 + 11044]]);
}

/// `clustered`: the result of every known node (this one included) arrives as the node produces it, one by one
#[test]
fn clustered_gives_one_result_per_node() {
    let base = 11061u16;
    let nodes: Vec<Node> = (0..3).map(|i| create_node("127.0.0.1", base + i)).collect();
    let out: Arc<std::sync::Mutex<Vec<Vec<i64>>>> = Arc::default();
    for n in nodes.iter().rev() {
        let (others, out) = (nodes.clone(), out.clone());
        let program = cdo! {
            [others, out]
            let me = on_all(get_my_node());
            let _start = local(get_mailbox_key::<String, String>(format!("start-{}", me.port)));
            let _n = local(add_nodes(others.clone()));
            let r = clustered(port_of_the_node());
            push(&out, r)
        };
        init_web_app(n.clone(), program).run(&mut Ctx::new());
    }
    std::thread::sleep(Duration::from_millis(300));
    put_mailbox_key(format!("start-{}", base), "go".to_string());
    let mut got = wait_for(&out, 3);
    got.sort();
    assert_eq!(got, vec![vec![11061], vec![11062], vec![11063]]);
}

/// `fold_nodes_at`: only the nodes of the list run the action, in whatever order the list has, and the leader is not in it
#[test]
fn fold_nodes_at_uses_only_the_nodes_of_the_list() {
    let base = 11081u16;
    let nodes: Vec<Node> = (0..3).map(|i| create_node("127.0.0.1", base + i)).collect();
    let out: Arc<std::sync::Mutex<Vec<i64>>> = Arc::default();
    for n in nodes.iter().rev() {
        let (others, out) = (nodes.clone(), out.clone());
        let program = cdo! {
            [others, out]
            let me = on_all(get_my_node());
            let _start = local(get_mailbox_key::<String, String>(format!("start-{}", me.port)));
            let _n = local(add_nodes(others.clone()));
            let r = fold_nodes_at(vec![others[2].clone(), others[1].clone()], |a, b| clift2(|a: i64, b: i64| a + b, a, b), conce(0i64),
                                  cdo! { let m = on_all(get_my_node()); local(lift(move || m.port as i64)) });
            push(&out, r)
        };
        init_web_app(n.clone(), program).run(&mut Ctx::new());
    }
    std::thread::sleep(Duration::from_millis(300));
    put_mailbox_key(format!("start-{}", base), "go".to_string());
    assert_eq!(wait_for(&out, 1), vec![11082 + 11083]);
}

/// `sync_nodes` with no nodes: the program does not go on anywhere
#[test]
fn sync_nodes_with_no_nodes_does_not_go_on() {
    let out: Arc<std::sync::Mutex<Vec<i64>>> = Arc::default();
    let o = out.clone();
    let program = cdo! {
        [o]
        let me = on_all(get_my_node());
        let _start = local(get_mailbox_key::<String, String>(format!("start-{}", me.port)));
        let _s = sync_nodes(vec![]);
        push(&o, 1)
    };
    init_web_app(create_node("127.0.0.1", 11101), program).run(&mut Ctx::new());
    std::thread::sleep(Duration::from_millis(300));
    put_mailbox_key("start-11101".to_string(), "go".to_string());
    std::thread::sleep(Duration::from_millis(700));
    assert!(out.lock().unwrap().is_empty());
}

/// A call to a node that is down is a `ConnectionError`; the handler switches to another node (chapter 14 of the book). The first
/// node is never started, the second one answers
#[test]
fn a_connection_error_switches_the_call_to_another_node() {
    let (leader, down, alive) = (create_node("127.0.0.1", 11121), create_node("127.0.0.1", 11122), create_node("127.0.0.1", 11123));
    let out: Arc<std::sync::Mutex<Vec<i64>>> = Arc::default();
    let work = port_of_the_node_single();
    let program = {
        let (out, work, down, alive) = (out.clone(), work.clone(), down.clone(), alive.clone());
        cdo! {
            [out, work, down, alive]
            let me = on_all(get_my_node());
            let _start = local(get_mailbox_key::<String, String>(format!("start-{}", me.port)));
            // the call to the node that is down gives None; then the same work goes to the other node
            let first = lift_cloud(|t| catcht(t.map(Some), |_: ConnectionError| once(None)), run_at(down.clone(), work.clone()));
            let r = if let Some(r) = first { conce(r) } else { run_at(alive.clone(), work.clone()) };
            push(&out, r)
        }
    };
    // every node runs the same program; only the leader gets the start signal
    init_web_app(alive.clone(), program.clone()).run(&mut Ctx::new());
    init_web_app(leader, program).run(&mut Ctx::new());
    std::thread::sleep(Duration::from_millis(300));
    put_mailbox_key("start-11121".to_string(), "go".to_string());
    assert_eq!(wait_for(&out, 1), vec![11123]);
}

fn port_of_the_node_single() -> Cloud<i64> {
    cdo! { let m = on_all(get_my_node()); local(lift(move || m.port as i64)) }
}

fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for f in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(f.file_name());
        if f.path().is_dir() { copy_dir(&f.path(), &target) } else { std::fs::copy(f.path(), target).unwrap(); }
    }
}

/// A `job` stores the closure of the job and all its predecessors, before the program goes on: the disk is copied right after the job
/// (nothing else writes: the policy is manual), and every closure file has its previous closure in the copy, up to the root
#[test]
fn a_job_stores_the_whole_path_of_closures_that_leads_to_it() {
    let base = std::env::temp_dir().join(format!("job-chain-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (dir0, dir1, snap) = (base.join("n0"), base.join("n1"), base.join("snapshot"));
    let (n0, n1) = (create_node("127.0.0.1", 11141), create_node("127.0.0.1", 11142));
    let done: Arc<std::sync::Mutex<Vec<i64>>> = Arc::default();
    let program = {
        let (n1, snap, dir1, done) = (n1.clone(), snap.clone(), dir1.clone(), done.clone());
        cdo! {
            [n1, snap, dir1, done]
            let me = on_all(get_my_node());
            let _start = local(get_mailbox_key::<String, String>(format!("start-{}", me.port)));
            let r = run_at(n1.clone(), cdo! {
                [n1, snap, dir1]
                let a = run_at(n1.clone(), local(lift(|| 1i64)));
                let b = run_at(n1.clone(), local(lift(|| 2i64)));
                let _j = job();
                let _s = on_all(lift({ let (snap, dir1) = (snap.clone(), dir1.clone()); move || copy_dir(&dir1, &snap) }));
                conce(a + b)
            });
            push(&done, r)
        }
    };
    let manual = SyncPolicy { frequency: None, ..SyncPolicy::default() };
    assert!(manual.flush_on_job);
    init_web_app_in_with(&dir1, manual.clone(), n1.clone(), program.clone()).run(&mut Ctx::new());
    init_web_app_in_with(&dir0, manual, n0.clone(), program).run(&mut Ctx::new());
    std::thread::sleep(Duration::from_millis(300));
    put_mailbox_key("start-11141".to_string(), "go".to_string());
    assert_eq!(wait_for(&done, 1), vec![3]);

    let files: Vec<_> = std::fs::read_dir(&snap).unwrap().flatten().filter(|f| f.path().is_file()).map(|f| f.file_name().to_string_lossy().to_string()).collect();
    assert!(files.len() >= 3, "closures on disk when the job went on: {files:?}");
    for f in &files {
        let text = std::fs::read_to_string(snap.join(f)).unwrap();
        let prev = serde_json::from_str::<serde_json::Value>(&text).unwrap()["prev"].as_str().unwrap().to_string();
        assert!(prev == "0-0" || files.contains(&prev), "{f} has its previous closure {prev} missing: {files:?}");
    }
    let jobs: Vec<_> = std::fs::read_dir(snap.join("jobs")).unwrap().flatten().map(|f| f.file_name().to_string_lossy().to_string()).collect();
    assert_eq!(jobs.len(), 1, "{jobs:?}");
    assert!(files.contains(&jobs[0]), "the closure of the job is stored: {jobs:?} {files:?}");
    let _ = std::fs::remove_dir_all(&base);
}
