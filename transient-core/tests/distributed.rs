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
    on_all(lift_io(move || out.lock().unwrap().push(v.clone())))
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
                let r = local_io(|| "HELLO".to_string());
                let _t1 = teleport();
                let _b = should_run_in(n1.clone());
                let r2 = local_io({ let r = r.clone(); move || (r.clone(), "WORLD".to_string()) });
                let _t2 = teleport();
                let _c = should_run_in(n0.clone());
                cpure(r2.clone())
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
                            let r = at_remote(cdo! { [n1] let _s = should_run_in(n1.clone()); local_io(move || x.to_string()) });
                            let _s0 = should_run_in(n0.clone());
                            cpure(r)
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
                        at_remote(cdo! { [n1] let _s = should_run_in(n1.clone()); local_io(move || x.to_string()) })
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
                cpure(r)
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
                    | cdo! { [n2] let _c = should_run_in(n2.clone()); local_io(|| "checkEmptyInRemoteNodeWhenTheRemoteCallbackToTheCaller".to_string()) })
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
            let r = lift_cloud(|t| collect(0, t), run_at(n1.clone(), cdo! { [n1] let _s = should_run_in(n1.clone()); local_io(|| "hello".to_string()) })
                | run_at(n2.clone(), cdo! { [n2] let _s = should_run_in(n2.clone()); local_io(|| "world".to_string()) }));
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
                run_at(n1.clone(), cdo! { [n1] let _s = should_run_in(n1.clone()); local_io(|| "HELLO ".to_string()) }),
                run_at(n2.clone(), cdo! { [n2] let _s = should_run_in(n2.clone()); local_io(|| "WORLD ".to_string()) }),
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
                let r = local_io(|| "HELLO".to_string());
                run_at(n2.clone(), cdo! { [n2, r] let _b = should_run_in(n2.clone()); cpure(format!("{r}WORLD")) })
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
                let h = local_io(|| "HELLO".to_string());
                let rf = on_all(lift_io(|| Arc::new(AtomicI64::new(0))));
                let r = run_at(n2.clone(), cdo! {
                    [rf, h]
                    let _w = on_all(lift_io({ let rf = rf.clone(); move || rf.store(1, Ordering::SeqCst) }));
                    local_io({ let h = h.clone(); move || (h.clone(), "WORLD".to_string()) })
                });
                run_at(n2.clone(), cdo! {
                    [rf, r]
                    let i = on_all(lift_io({ let rf = rf.clone(); move || rf.load(Ordering::SeqCst) }));
                    local_io({ let r = r.clone(); move || (r.clone(), "WORLD".to_string(), i) })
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
        local_io(move || {
            std::thread::sleep(Duration::from_millis(delay_ms));
            i
        })
    })
}

/// the value of an applicative is the same in every node: each node answers the value that it got
fn same_in_every_node(nodes: Vec<Node>, r: Vec<i64>) -> Cloud<Vec<Vec<i64>>> {
    let call = |n: Node, r: Vec<i64>| run_at(n, local_io(move || r.clone()));
    cdo! {
        [nodes, r, call]
        let a = call(nodes[1].clone(), r.clone());
        let b = call(nodes[2].clone(), r.clone());
        let c = call(nodes[3].clone(), r.clone());
        cpure(vec![a, b, c])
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
        let mono = |c: Cloud<i64>| clift2(|a: i64, _: ()| vec![a], c, cpure(()));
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
        let one = |c: Cloud<i64>| clift2(|a: i64, _: ()| vec![a], c, cpure(()));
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
                let a = run_at(me.clone(), local_io(|| 5i64));
                let b = run_at(me.clone(), local_io(|| 6i64));
                cpure((a, b))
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
            run_at(n.clone(), local_io(move || { c.fetch_add(1, Ordering::SeqCst); })) | rest
        });
        cdo! {
            [n1, out, calls]
            let _go = go();
            let _x = run_at(n1.clone(), cdo! { [calls] let _c = calls.clone(); cempty::<()>() }) | cpure(());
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
            let back = run_at(n1.clone(), local_io(|| "BACK".to_string()));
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
