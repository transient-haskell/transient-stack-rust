//! The browser side of `features/hello.rs`: it connects to the server that serves the page through a WebSocket
#![cfg(target_arch = "wasm32")]

use axiom::*;
use transient_core::*;
use wasm_bindgen::prelude::*;

#[path = "features/hello.rs"]
mod hello;

#[wasm_bindgen(start)]
pub fn main() {
    run(init_browser_app(hello::feature()));
}
