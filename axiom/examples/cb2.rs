//! Two check boxes combined with `<>`, read with `<$>` (`Cb2.hs`)
#![cfg(target_arch = "wasm32")]

use axiom::*;
use transient_core::*;
use wasm_bindgen::prelude::*;

fn page() -> Trans<()> {
    let box_of = |checked: bool, name: &str, label: &str| set_check_box(checked, name.to_string()).append_html(b(label.to_string())).fire(BrowserEvent::OnClick);
    tdo! {
        let rs = render(check_boxes_and(box_of(false, "Red", "red"), box_of(true, "Green", "green")).map(|CheckBoxes(x)| x));
        render(raw_html(" returns: ".to_elem() + b(format!("[{}]", rs.iter().map(|x| format!("{x:?}")).collect::<Vec<_>>().join(",")))))
    }
}

#[wasm_bindgen(start)]
pub fn main() {
    run(page());
}
