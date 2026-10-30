//! A text box and a submit button: the button makes the box be read (`Form.hs`)
#![cfg(target_arch = "wasm32")]

use axiom::*;
use transient_core::*;
use wasm_bindgen::prelude::*;

fn page() -> Trans<()> {
    tdo! {
        let name = render(input_string(Some("world")).within(div).at_end_again(input_submit("greet".to_string()).fire(BrowserEvent::OnClick)));
        render(raw_html(p(format!("hello {name}"))))
    }
}

#[wasm_bindgen(start)]
pub fn main() {
    start(page());
}
