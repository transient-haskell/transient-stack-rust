//! `Chat2.hs`: the same in the monad of the cloud, in the browser (`onBrowser`)
#![cfg(target_arch = "wasm32")]

use axiom::*;
use transient_core::*;
use wasm_bindgen::prelude::*;

fn app() -> Cloud<()> {
    let entry = box_cell::<String>("msg").attr("size", "60");
    on_browser(cdo! {
        [entry]
        let (nick, text) = local(render(
            wlift2(
                |nick, text| (nick, text),
                input_string(Some("anonymous")).attr("size", "10").fire(BrowserEvent::OnChange) | wpure("anonymous".to_string()),
                entry.mk(None).fire(BrowserEvent::OnChange),
            )
            .at_end_again(input_submit("send".to_string()).append_html(br())),
        ));
        local(render(raw_html(p(format!("{nick}> {text}")))));
        cempty::<()>()
    })
}

#[wasm_bindgen(start)]
pub fn main() {
    run(init_browser_app(app()));
}
