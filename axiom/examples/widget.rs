//! A text box that raises the event of the change (`Widget.hs`)
#![cfg(target_arch = "wasm32")]

use axiom::*;
use transient_core::*;
use wasm_bindgen::prelude::*;

fn page() -> Trans<()> {
    tdo! {
        let name = render(input_string(Some("world")).fire(BrowserEvent::OnChange));
        render(raw_html(p(format!("hello {name}"))))
    }
}

#[wasm_bindgen(start)]
pub fn main() {
    start(page());
}
