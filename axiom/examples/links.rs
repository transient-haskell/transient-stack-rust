//! Links with a text after each one: the three stay and the click on one gives its value (`Links.hs`)
#![cfg(target_arch = "wasm32")]

use axiom::*;
use transient_core::*;
use wasm_bindgen::prelude::*;

fn page() -> Trans<()> {
    tdo! {
        let op = render(
            wlink("A".to_string(), b("link-a")).append_html("   ".to_elem()) |
            wlink("B".to_string(), b("link-b")).append_html("   ".to_elem()) |
            wlink("C".to_string(), b("link-c")),
        );
        render(raw_html(" chose: ".to_elem() + b(format!("{op:?}"))))
    }
}

#[wasm_bindgen(start)]
pub fn main() {
    run(page());
}
