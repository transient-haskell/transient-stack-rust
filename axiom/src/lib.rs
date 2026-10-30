//! Axiom: widgets that run in the browser and compose with the operators of Transient (a port of `GHCJS.HPlay.View`).

pub mod perch;
pub mod view;
pub mod cell;
pub use perch::*;
pub use view::*;
pub use cell::*;

/// Starts a page: the panics go to the console of the browser, and the computation runs in the event loop (`keep`)
pub fn run<A: Send + 'static>(page: transient_core::Trans<A>) {
    std::panic::set_hook(Box::new(|info| web_sys::console::error_1(&format!("{info}").into())));
    transient_core::start(page);
}
