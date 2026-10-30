//! Computations in the monad of the widgets, without rendering (`Calc.hs`): the value is shown in the page
#![cfg(target_arch = "wasm32")]

use axiom::*;
use transient_core::*;
use wasm_bindgen::prelude::*;

/// `x <- return 2; y <- liftIO (return 3); z <- (empty <|> return 10); w <- (+) <$> return 1 <*> return 4; return (x + y + z + w)`
fn calc() -> Widget<i64> {
    wpure(2).and_then(|x| {
        wpure(3).and_then(move |y| {
            (no_widget() | wpure(10)).and_then(move |z| {
                wlift2(|a, b| a + b, wpure(1), wpure(4)).and_then(move |w| wpure(x + y + z + w))
            })
        })
    })
}

fn page() -> Trans<()> {
    tdo! {
        let r = run_body(calc());
        render(raw_html(p(format!("RESULT {r}"))))
    }
}

#[wasm_bindgen(start)]
pub fn main() {
    run(page());
}
