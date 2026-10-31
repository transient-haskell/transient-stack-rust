//! The browser side of `webfib/app.rs`
#![cfg(target_arch = "wasm32")]

use axiom::*;
use transient_core::*;
use wasm_bindgen::prelude::*;

#[path = "webfib/app.rs"]
mod app;

#[wasm_bindgen(start)]
pub fn main() {
    run(init_browser_app(app::main_app()));
}
