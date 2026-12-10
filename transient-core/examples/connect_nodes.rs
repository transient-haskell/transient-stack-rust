//! A node for the tests of `connect` (`ConnectNodes.hs`). The console command `add/<host>/<port>/y` connects to a node to
//! exchange the lists; `dump` writes in `RESULT.txt`, after a while, the ports of the nodes that this one knows.
//!
//! ```text
//! connect_nodes -p start/127.0.0.1/9000
//! ```

use transient_core::*;

fn main() {
    let dump = cdo! {
        local(option("dump", "write the known nodes in RESULT.txt after a while"));
        local(lift(|| std::thread::sleep(std::time::Duration::from_secs(4))));
        let nodes = local(get_nodes());
        local(lift(move || {
            let mut ports: Vec<u16> = nodes.iter().map(|n| n.port).collect();
            ports.sort();
            std::fs::write("RESULT.txt", format!("{ports:?}\n").replace(' ', "")).expect("RESULT.txt");
        }))
    };
    keep::<(), _>(init_node(input_nodes() | dump));
}
