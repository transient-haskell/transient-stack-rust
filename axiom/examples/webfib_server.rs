//! The server side of `webfib/app.rs`: `webfib_server --start localhost:8000` serves the page and the wasm from `./static`.
//! It is the program of the README of Transient: `main = keep . initNode $ inputNodes <|> webFib <|> distribStream`.
use transient_core::*;

#[path = "webfib/app.rs"]
mod app;

fn main() {
    let _: Result<(), String> = keep(init_node(app::main_app()));
}
