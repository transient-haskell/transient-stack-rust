//! One check box: the click unchecks it (`Cb3.hs`)
#![cfg(target_arch = "wasm32")]

use axiom::*;
use transient_core::*;
use wasm_bindgen::prelude::*;

fn page() -> Trans<()> {
    tdo! {
        let rs = render(get_check_boxes(set_check_box(true, "Green".to_string()).append_html(b("green")).fire(BrowserEvent::OnClick)));
        render(raw_html(" returns: ".to_elem() + b(format!("[{}]", rs.iter().map(|x| format!("{x:?}")).collect::<Vec<_>>().join(",")))))
    }
}

#[wasm_bindgen(start)]
pub fn main() {
    run(page());
}
