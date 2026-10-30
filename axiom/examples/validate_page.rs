//! `validate`: a box whose value is accepted only if the check says so; if not, the message goes in red next to it
#![cfg(target_arch = "wasm32")]

use axiom::*;
use transient_core::*;
use wasm_bindgen::prelude::*;

fn page() -> Trans<()> {
    tdo! {
        let age = render(
            validate(input_int(None), |n| (*n <= 0).then(|| "must be positive".to_string()))
                .at_end_again(input_submit("ok".to_string()).fire(BrowserEvent::OnClick)),
        );
        render(raw_html(p(format!("age: {age}"))))
    }
}

#[wasm_bindgen(start)]
pub fn main() {
    run(page());
}
