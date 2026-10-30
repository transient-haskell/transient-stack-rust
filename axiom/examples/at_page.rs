//! `at`: what a widget draws goes to the element that the selector names, and `get_bool`
#![cfg(target_arch = "wasm32")]

use axiom::*;
use transient_core::*;
use wasm_bindgen::prelude::*;

fn page() -> Trans<()> {
    tdo! {
        render(raw_html(div(p("target")).attr("id", "target")));
        render(at("#target", UpdateMethod::Append, raw_html(p("moved here"))));
        let yes = render(get_bool(true, "yes", "no").fire(BrowserEvent::OnClick));
        render(raw_html(p(format!("bool: {yes}"))))
    }
}

#[wasm_bindgen(start)]
pub fn main() {
    run(page());
}
