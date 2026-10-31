//! The server side of `features/hello.rs`: it serves the page and the wasm from `./static`, and accepts the WebSocket of the browser.
//!
//! ```text
//! remote_server --start localhost:8000
//! ```

use transient_core::*;

#[path = "features/hello.rs"]
mod hello;

fn main() {
    let _: Result<(), String> = keep(init_node(hello::feature()));
}
