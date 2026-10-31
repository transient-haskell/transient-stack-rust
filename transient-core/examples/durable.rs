//! A computation that survives `kill -9`. What each step returns is written to a log; a restarted process replays the log up to
//! the last `job()` and goes on from there, without executing the first steps again.
//!
//! ```text
//! cargo run --offline --example durable -- --start localhost:8000 --go          # prints 1 and 2: `kill -9` it now
//! cargo run --offline --example durable -- --start localhost:8000 --jobs exec   # prints 2 and 3: 1 comes from the log
//! ```
//!
//! The log is in `.tcachedata`, in the current directory.

use std::time::Duration;
use transient_core::*;

pub fn order() -> Cloud<()> {
    cdo! {
        run_jobs();
        local(option("go", "place an order"));
        let charged = local_io(|| {
            println!("1. card charged");
            42i64
        });
        job();
        local_io(|| {
            println!("2. shipping (kill me now)");
            std::thread::sleep(Duration::from_secs(10));
            0i64
        });
        local_io(move || println!("3. done: {charged} charged exactly once"))
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let _: Result<(), String> = keep_args(&args, init_node(order()));
}
