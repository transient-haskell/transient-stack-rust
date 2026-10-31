//! `Chat2.hs`, alone in a page (the code is in `features/chat.rs`)
#![cfg(target_arch = "wasm32")]

use axiom::*;
use transient_core::*;
use wasm_bindgen::prelude::*;

#[path = "features/chat.rs"]
mod chat;

#[wasm_bindgen(start)]
pub fn main() {
    run(init_browser_app(chat::feature()));
}
