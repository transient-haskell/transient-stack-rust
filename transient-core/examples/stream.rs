//! A program of the README of Transient (`distribStream`): a stream from every node of the cluster, composed with `input_nodes`.
//!
//! ```text
//! cargo run --offline --example stream -- --start localhost:8000
//! cargo run --offline --example stream -- --start localhost:8001 --add localhost:8000 n   # another node: type fire here
//! ```
//!
//! Typing `fire` in the console of a node makes **every** node of the cluster stream "hello world" to it (`clustered`): the node
//! prints what each one sends as it arrives. The program is `input_nodes() | distrib_stream()`: the alternatives are composed with
//! `|`, as `<|>` is in Haskell, and each one waits for its own event (a line in the console) without disturbing the other.
//!
//! The other program of that README, `webFib`, is written with the widgets of Axiom, which run in the browser: it is not ported.

use transient_core::*;

/// Streams "hello world" from all the connected nodes when `fire` is entered in the console
pub fn distrib_stream() -> Cloud<()> {
    cdo! {
        local(option("fire", "fire"));
        // `take 10 (repeat "hello world")`: the original streams without end
        let r = clustered(local(choose(vec!["hello world".to_string(); 10])));
        local(lift(move || println!("{r}")))
    }
}

fn main() {
    println!("Run it with: stream --start localhost:8000   and enter fire in the console");
    // the tests pass the name of the program first (`<example> <program> -p <path>`)
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rest = if args.first().is_some_and(|a| !a.starts_with('-')) { &args[1..] } else { &args[..] };
    let _: Result<(), String> = keep_args(rest, init_node(input_nodes() | distrib_stream()));
}
