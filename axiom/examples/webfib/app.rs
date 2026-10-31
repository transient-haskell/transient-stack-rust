//! The program of the README of Transient: `inputNodes <|> webFib <|> distribStream`. The browser and the server run the same one, so that
//! the log that the browser writes is the path that the server follows; the parts that use the console are only for the server.

use transient_core::*;

#[path = "../features/fib.rs"]
mod fib;
#[allow(dead_code)]
#[path = "../../../transient-core/examples/stream.rs"]
mod stream;

pub fn main_app() -> Cloud<()> {
    on_server(input_nodes()) | fib::feature() | on_server(stream::distrib_stream())
}
