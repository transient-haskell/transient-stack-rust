//! The server side of `master/app.rs`: it serves the page and the wasm from `./static`, accepts the WebSocket of the browser, and
//! has the console (`fire`, `go`, `nodes`, `add`) and the REST questions of the other examples.
//!
//! ```text
//! master_server --start localhost:8000
//! ```

use transient_core::*;

#[path = "master/app.rs"]
mod app;

fn main() {
    let _: Result<(), String> = keep(init_node(app::master()));
}
