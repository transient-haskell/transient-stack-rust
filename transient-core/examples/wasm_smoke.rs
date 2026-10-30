//! The core in the browser (or node): what the cooperative scheduler does. Build and run it with `wasm-bindgen`:
//!
//! ```text
//! cargo build --example wasm_smoke --target wasm32-unknown-unknown
//! wasm-bindgen --target nodejs --out-dir out target/wasm32-unknown-unknown/debug/examples/wasm_smoke.wasm
//! node -e "require('./out/wasm_smoke.js').run()"
//! ```
#![cfg(target_arch = "wasm32")]

use std::time::Duration;
use transient_core::*;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console)]
    fn log(text: &str);
}

/// Three results in parallel, one after the other (`threads 1`), and an alternative
#[wasm_bindgen]
pub fn run() {
    let parallel = tdo! {
        let x = choose(vec![1, 2, 3]);
        sleep(Duration::from_millis(100));
        lift_io(move || log(&format!("parallel {x}")))
    };
    let one_at_a_time = tdo! {
        let x = threads(1, choose(vec![1, 2, 3]));
        sleep(Duration::from_millis(100));
        lift_io(move || log(&format!("one at a time {x}")))
    };
    start(parallel | one_at_a_time);
}
