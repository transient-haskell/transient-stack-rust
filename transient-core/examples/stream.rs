//! The two programs of the README of Transient, and the program that combines them.
//!
//! ```text
//! cargo run --offline --example stream -- --start localhost:8000                 # both
//! cargo run --offline --example stream -- --start localhost:8001 --add localhost:8000 n   # another node
//! ```
//!
//! * `distrib_stream`: typing `fire` in the console of a node makes **every** node of the cluster stream "hello world" to it
//!   (`clustered`): the node prints what each one sends as it arrives.
//! * `web_fib`: a page with a link. When you click it the **server** computes the Fibonacci numbers one per second, prints
//!   each one, and sends it to the browser, which shows it. Open <http://localhost:8000/>.
//!
//! The program is the three of them together, composed with `|` as `<|>` is in Haskell: `input_nodes() | web_fib() | distrib_stream()`.
//! Each alternative waits for its own event (a line in the console, a click in the page) and they do not disturb each other.
//!
//! In the original, `web_fib` is written in the code that runs in the browser (`onBrowser`, `render`, `atRemote`); here the page
//! is plain HTML that calls the endpoint, and the server part is the same: `threads 1 . choose $ take 10 fibs`.

use serde_json::json;
use std::thread;
use std::time::Duration;
use transient_core::*;

/// Streams "hello world" from all the connected nodes when `fire` is entered in the console
fn distrib_stream() -> Cloud<()> {
    cdo! {
        local(option("fire", "fire"));
        // `take 10 (repeat "hello world")`: the original streams without end
        let r = clustered(local(choose(vec!["hello world".to_string(); 10])));
        local_io(move || println!("{r}"))
    }
}

/// A link in the browser; when it is clicked, the server streams the first Fibonacci numbers, one per second
fn web_fib() -> Cloud<()> {
    cdo! {
        minput::<(), _>("fib", "hello fibonacci numbers");
        let n = local(threads(1, choose(fibs(10))));
        local_io(move || {
            println!("{n}");
            thread::sleep(Duration::from_secs(1));
        });
        moutput(&json!({ "fib": n }))
    }
}

fn fibs(count: usize) -> Vec<i64> {
    std::iter::successors(Some((0, 1)), |&(a, b)| Some((b, a + b))).map(|(a, _)| a).take(count).collect()
}

fn main() {
    // the page is `./static/index.html`: when the program is not run from a directory that has it, use the one of the example
    if !std::path::Path::new("static").exists() {
        std::env::set_current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/stream")).unwrap();
    }
    println!("Run it with: stream --start localhost:8000   and open http://localhost:8000/   (enter fire in the console)");
    // the tests pass the name of the program first (`<example> <program> -p <path>`)
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rest = if args.first().is_some_and(|a| !a.starts_with('-')) { &args[1..] } else { &args[..] };
    let _: Result<(), String> = keep_args(rest, init_node(input_nodes() | web_fib() | distrib_stream()));
}
