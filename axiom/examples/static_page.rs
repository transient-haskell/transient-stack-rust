//! A `render` in every line, no events (`Static.hs`)
#![cfg(target_arch = "wasm32")]

use axiom::*;
use transient_core::*;
use wasm_bindgen::prelude::*;

fn page() -> Trans<()> {
    tdo! {
        render(raw_html(p("one")));
        let n = pure(2);
        render(raw_html(p(format!("two {n}"))).within(div));
        render(raw_html(p("three")))
    }
}

#[wasm_bindgen(start)]
pub fn main() {
    start(page());
}
