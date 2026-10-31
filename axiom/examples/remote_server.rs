//! The server side of `remote/app.rs`: it serves the page and the wasm from `./static`, and accepts the WebSocket of the browser.
//!
//! ```text
//! remote_server --start localhost:8000
//! ```

use transient_core::*;

#[path = "remote/app.rs"]
mod app;

fn main() {
    let _: Result<(), String> = keep(init_node(app::app()));
}
