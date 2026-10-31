//! `Chat1.hs`: the name has a default value with an alternative, so the applicative completes when only the message changes
#![cfg(target_arch = "wasm32")]

use axiom::*;
use transient_core::*;
use wasm_bindgen::prelude::*;

fn page() -> Trans<()> {
    let entry = box_cell::<String>("msg").attr("size", "60");
    tdo! {
        [entry]
        let (nick, text) = render(
            wlift2(
                |nick, text| (nick, text),
                input_string(Some("anonymous")).attr("size", "10").fire(BrowserEvent::OnChange) | wpure("anonymous".to_string()),
                entry.mk(None).fire(BrowserEvent::OnChange),
            )
            .at_end_again(input_submit("send".to_string()).append_html(br())),
        );
        render(raw_html(p(format!("{nick}> {text}"))))
    }
}

#[wasm_bindgen(start)]
pub fn main() {
    run(page());
}
