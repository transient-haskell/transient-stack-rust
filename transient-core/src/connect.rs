//! Exchange of the lists of nodes between two clusters (`connect'`).

use super::*;
use net::{peer_may_be, Pool};
use node::{connection, Node, NodeList};

/// Reconciles the list of nodes of this cluster with that of `remote`, which is already part of other one: all the nodes
/// of both end up with the same list (`connect'`).
///
/// The remote node only adds the nodes of the caller and returns its own list. The caller then gives the union of both
/// to every node of both clusters, so all the calls are of a single hop.
pub fn connect(remote: Node) -> Cloud<()> {
    loggedc(cdo! {
        [remote]
        let nodes = local(get_nodes());
        local(lift({ let remote = remote.clone(); move || println!("connecting to: {}:{}", remote.host, remote.port) }));
        let theirs = run_at(remote.clone(), interchange(nodes.clone(), remote.clone()));
        // the nodes of both clusters, each one once: the ones of the caller first
        let all = conce(union(&nodes, &theirs));
        fold_nodes_at(
            all.clone(),
            |a: Cloud<()>, b: Cloud<()>| clift2(|_, _| (), a, b),
            conce(()),
            local(add_nodes(all.clone())),
        )
    })
}

/// `a` followed by the nodes of `b` that are not in it
fn union(a: &[Node], b: &[Node]) -> Vec<Node> {
    let mut all = a.to_vec();
    all.extend(b.iter().filter(|n| !a.contains(n)).cloned());
    all
}

/// In the called node: receives the nodes of the caller (the first one is the caller) and returns its own
fn interchange(nodes: Vec<Node>, remote: Node) -> Cloud<Vec<Node>> {
    local(Trans::new(move |ctx| {
        // the calls back to the caller use the connection that it has opened
        let conn = connection(ctx);
        let caller = nodes[0].clone();
        // with mutual TLS the caller can not take the name, and so the calls, of another node
        if !peer_may_be(&conn, &caller.host) {
            println!("refused: the certificate of the caller is not for {}", caller.host);
            return None;
        }
        *conn.remote_node.lock().unwrap() = Some(caller.clone());
        let pool = ctx.get::<Arc<Pool>>().expect("connect: use init_node");
        pool.0.lock().unwrap().insert(caller, (*conn).clone());

        println!("New nodes: {nodes:?}");
        // add before reading: of two nodes that connect at the same time, the second one sees the first
        add_nodes(nodes.clone()).run(ctx);

        let list = ctx.get::<NodeList>().expect("connect: use init_node");
        let mut known = list.0.lock().unwrap();
        // the first node (this one) has the address by which it has been called
        known[0] = remote.clone();
        Some(known.clone())
    }))
}
