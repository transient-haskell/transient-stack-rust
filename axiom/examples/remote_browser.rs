//! The browser side of `remote/app.rs`: it connects to the server that serves the page through a WebSocket
#![cfg(target_arch = "wasm32")]

use axiom::*;
use transient_core::*;
use wasm_bindgen::prelude::*;

#[path = "remote/app.rs"]
mod app;

#[wasm_bindgen(start)]
pub fn main() {
    run(init_browser_app(app::app()));
}
