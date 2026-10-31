//! `axiom/tests/widgets.hs`, alone in a page (the code is in `features/widgets.rs`)
#![cfg(target_arch = "wasm32")]

use axiom::*;
use wasm_bindgen::prelude::*;

#[path = "features/widgets.rs"]
mod widgets;

#[wasm_bindgen(start)]
pub fn main() {
    run(widgets::page());
}
