//! Patterns of distributed computation built on `run_at`, `wormhole` and `teleport`: the ways of running a computation in many
//! nodes and of combining what they produce (`Transient.Move.Patterns` in the original).

use super::*;

/// Runs `proc` in all the known nodes, this one included, and gives each result as soon as a node produces it (`clustered`,
/// which is `foldNodes (<|>) empty`). The original only takes the nodes with the same services; here a node has none.
pub fn clustered<A: Loggable + Clone + Send + Sync + 'static>(proc: Cloud<A>) -> Cloud<A> {
    loggedc(cdo! {
        [proc]
        let nodes = local(get_nodes());
        nodes.into_iter().rev().fold(cempty(), |rest, node| run_at(node, proc.clone()) | rest)
    })
}

/// A variant of `clustered` that waits for the responses of all the nodes and joins them with `mappend` (`mclustered`, which is
/// `foldNodes (<>) mempty`). Like in every applicative, nothing is produced until all the nodes have answered at least once.
pub fn mclustered<A: Monoid + Loggable + Clone + Send + Sync + 'static>(proc: Cloud<A>) -> Cloud<A> {
    loggedc(cdo! {
        [proc]
        let nodes = local(get_nodes());
        nodes.into_iter().rev().fold(cpure(A::mempty()), |rest, node| clift2(|a: A, b: A| a.mappend(b), run_at(node, proc.clone()), rest))
    })
}

/// `syncNodes nodes`: the rest of the program goes on in every node of the list, each one with the execution stack that led to this
/// point. It is a `wormhole(node, teleport())` to each node, joined with `|`. What each node had at this point (for example
/// the items of a stream of its own) is seen, in every node, as one more item of a stream. A teleport to the own node is
/// transparent, so the list can include the local node.
pub fn sync_nodes(nodes: Vec<Node>) -> Cloud<()> {
    nodes.into_iter().map(|n| wormhole(n, teleport())).reduce(|a, b| a | b).expect("sync_nodes: no nodes")
}

/// A computation in two levels, peer to peer, with no single point of centralisation or of failure. Every peer runs this: it
/// collects, for `duration` microseconds, the results of `work` in the workers that announce themselves to it at runtime
/// (by putting their node in the `workers-<port of the peer>` mailbox: see `put_mailbox_key`), and then `sync_nodes` makes the
/// aggregate of each peer arrive at all the peers. The workers are not known when the program starts. The collection is a
/// `collectc`: the results are kept (`job`) if the communication or a node fails.
///
/// The workers run the same program: it is the one that decides, in each node, what is a peer and what is a worker.
pub fn federated<A>(peers: Vec<Node>, duration: u64, work: Cloud<A>) -> Cloud<Vec<A>>
where
    A: Loggable + serde::Serialize + serde::de::DeserializeOwned + Clone + Send + Sync + 'static,
{
    cdo! {
        [peers, work]
        let aggregated = collectc(0, duration, cdo! {
            [work]
            let me = on_all(get_my_node());
            let worker = local(get_mailbox_key::<String, Node>(format!("workers-{}", me.port)));
            run_at(worker, cdo! {
                [work]
                let r = work.clone();
                let _j = job();
                cpure(r)
            })
        });
        let _s = sync_nodes(peers.clone());
        cpure(aggregated)
    }
}
