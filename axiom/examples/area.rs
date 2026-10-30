//! A text area and a button that gives its content (`Area.hs`)
#![cfg(target_arch = "wasm32")]

use axiom::*;
use transient_core::*;
use wasm_bindgen::prelude::*;

fn page() -> Trans<()> {
    tdo! {
        let c = render(
            html_before(h1("Area"), html_before(p("Return the frequencies"),
                text_area("").attr("placeholder", "enter the content").attr("rows", "4").attr("cols", "80").append_html(br())))
            .at_end_again(input_submit("send".to_string()).fire(BrowserEvent::OnClick).append_html(br())),
        );
        render(raw_html(p(format!("got: {c}"))))
    }
}

#[wasm_bindgen(start)]
pub fn main() {
    run(page());
}
