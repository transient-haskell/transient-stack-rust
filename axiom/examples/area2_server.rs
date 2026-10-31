//! The server side of `area2/app.rs`
use transient_core::*;

#[path = "area2/app.rs"]
mod app;

fn main() {
    let _: Result<(), String> = keep(init_node(app::app()));
}
