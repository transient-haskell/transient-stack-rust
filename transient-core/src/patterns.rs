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
/// `foldNodes (<>) mempty`). Nothing is produced until all the nodes have answered at least once.
pub fn mclustered<A: Monoid + Loggable + Clone + Send + Sync + 'static>(proc: Cloud<A>) -> Cloud<A> {
    loggedc(cdo! {
        [proc]
        let nodes = local(get_nodes());
        nodes.into_iter().rev().fold(conce(A::mempty()), |rest, node| clift2(|a: A, b: A| a.mappend(b), run_at(node, proc.clone()), rest))
    })
}

/// Applies `proc` in all the known nodes, this one included, and puts the results together with `op`, starting with `init`
/// (`foldNodes`): `fold_nodes_at` with the known nodes.
pub fn fold_nodes<A, B, F>(op: F, init: Cloud<A>, proc: Cloud<B>) -> Cloud<A>
where
    A: Loggable + Clone + Send + Sync + 'static,
    B: Loggable + Clone + Send + Sync + 'static,
    F: Fn(Cloud<B>, Cloud<A>) -> Cloud<A> + Clone + Send + Sync + 'static,
{
    loggedc(cdo! {
        [op, init, proc]
        let nodes = local(get_nodes());
        fold_nodes_at(nodes, op.clone(), init.clone(), proc.clone())
    })
}

/// Applies `proc` in each node of the list with `run_at` and puts the results together with `op`, starting with `init`
/// (`foldNodes'`): `op(run_at(n1, proc), op(run_at(n2, proc), ... init))`. With `|` each result is given as it arrives; with an
/// operator of the applicative (`clift2`) nothing is given until all the nodes have answered, and then each new result
/// of a node gives a new combination.
pub fn fold_nodes_at<A, B, F>(nodes: Vec<Node>, op: F, init: Cloud<A>, proc: Cloud<B>) -> Cloud<A>
where
    A: Loggable + Clone + Send + Sync + 'static,
    B: Loggable + Clone + Send + Sync + 'static,
    F: Fn(Cloud<B>, Cloud<A>) -> Cloud<A>,
{
    nodes.into_iter().rev().fold(init, |rest, node| op(run_at(node, proc.clone()), rest))
}

/// Crawls the network from this node: runs `action` in each node that it discovers and puts the results together with `op`
/// (`foldNet`). Each node is asked for the nodes it knows, and so on, never visiting twice the same node. Only the first
/// result is given: the `|` of the crawl would give a result for every combination otherwise.
pub fn fold_net<A, F>(op: F, init: Cloud<A>, action: Cloud<A>) -> Cloud<A>
where
    A: Loggable + Clone + Send + Sync + 'static,
    F: Fn(Cloud<A>, Cloud<A>) -> Cloud<A> + Clone + Send + Sync + 'static,
{
    cdo! {
        [op, init, action]
        // one per execution: it lets pass only the first result
        let given = on_all(lift(|| Arc::new(std::sync::atomic::AtomicBool::new(false))));
        let r = explore_net_exclude(op.clone(), init.clone(), action.clone(), Vec::new());
        let before = local(lift({ let given = given.clone(); move || given.swap(true, std::sync::atomic::Ordering::SeqCst) }));
        if before { cempty() } else { conce(r.clone()) }
    }
}

/// `action` in this node and, with `op`, in all the nodes that are not in `exclude` and that this node knows. Each one of them
/// does the same, excluding the nodes already explored.
fn explore_net_exclude<A, F>(op: F, init: Cloud<A>, action: Cloud<A>, exclude: Vec<Node>) -> Cloud<A>
where
    A: Loggable + Clone + Send + Sync + 'static,
    F: Fn(Cloud<A>, Cloud<A>) -> Cloud<A> + Clone + Send + Sync + 'static,
{
    let other = cdo! {
        [op, init, action, exclude]
        let me = local(get_my_node());
        let nodes = local(get_nodes());
        {
            // the first of the nodes is this one
            let mut explored = vec![me.clone()];
            explored.extend(exclude.iter().filter(|n| **n != me).cloned());
            let to_explore: Vec<Node> = nodes.iter().skip(1).filter(|n| !explored.contains(n)).cloned().collect();
            let mut next = explored.clone();
            next.extend(nodes.iter().filter(|n| !explored.contains(n)).cloned());
            fold_nodes_at(to_explore, op.clone(), init.clone(), explore_net_exclude(op.clone(), init.clone(), action.clone(), next))
        }
    };
    loggedc(op(action, other))
}

/// Runs `action` in all the nodes that can be discovered from this one and joins all the results with `mappend` (`exploreNet`)
pub fn explore_net<A: Monoid + Loggable + Clone + Send + Sync + 'static>(action: Cloud<A>) -> Cloud<A> {
    fold_net(|a: Cloud<A>, b: Cloud<A>| clift2(|x: A, y: A| x.mappend(y), a, b), conce(A::mempty()), action)
}

/// Runs `action` in all the nodes that can be discovered from this one and gives the first result (`exploreNetUntil`)
pub fn explore_net_until<A: Loggable + Clone + Send + Sync + 'static>(action: Cloud<A>) -> Cloud<A> {
    fold_net(|a: Cloud<A>, b: Cloud<A>| a | b, cempty(), action)
}

/// `syncNodes nodes`: the rest of the program goes on in every node of the list, each one with the execution stack that led to this
/// point. It is a `wormhole(node, teleport())` to each node, joined with `|`. What each node had at this point (for example
/// the items of a stream of its own) is seen, in every node, as one more item of a stream. A teleport to the own node is
/// transparent, so the list can include the local node. With no nodes the program does not go on anywhere.
pub fn sync_nodes(nodes: Vec<Node>) -> Cloud<()> {
    nodes.into_iter().rev().fold(cempty(), |rest, n| wormhole(n, teleport()) | rest)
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
                conce(r)
            })
        });
        let _s = sync_nodes(peers.clone());
        conce(aggregated)
    }
}
