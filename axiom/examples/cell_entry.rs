//! A box that is a cell: when its content changes the page shows it and the box is emptied with `set` (`Chat1.hs` does it with `.=`)
#![cfg(target_arch = "wasm32")]

use axiom::*;
use transient_core::*;
use wasm_bindgen::prelude::*;

fn page() -> Trans<()> {
    let entry = box_cell::<String>("msg").attr("size", "30");
    tdo! {
        [entry]
        let sent = render(entry.mk(Some("write here".to_string())).fire(BrowserEvent::OnChange));
        lift_io({ let entry = entry.clone(); move || entry.set(String::new()) });
        render(raw_html(p(format!("sent: {sent}"))));
        empty()
    }
}

#[wasm_bindgen(start)]
pub fn main() {
    run(page());
}
