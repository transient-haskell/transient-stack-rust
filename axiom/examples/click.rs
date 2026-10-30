//! `render (wbutton ..)` and a `render` after it: a click draws `clicked` in the gap of the button (`Click.hs`)
#![cfg(target_arch = "wasm32")]

use axiom::*;
use transient_core::*;
use wasm_bindgen::prelude::*;

fn page() -> Trans<()> {
    tdo! {
        render(wbutton(1, "go"));
        render(raw_html(p("clicked")))
    }
}

#[wasm_bindgen(start)]
pub fn main() {
    start(page());
}
