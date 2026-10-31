//! The whole program: every example in one.
//!
//! Each piece is a module that does one thing and knows nothing about the others. The program is the list of what it has. To add a
//! functionality, write it as a function that gives a `Cloud<()>` and add a line to the list with `|`: the lines that are already there are
//! not edited, and each piece goes on working as it did alone. To take one away, delete its line.
//!
//! The browser and the server run this same list. The pieces that use the console are for the server (`on_server`); the ones that draw
//! the page are for the browser (`on_browser`, inside each of them).

use transient_core::*;

#[path = "../features/area.rs"]
mod area;
#[path = "../features/chat.rs"]
mod chat;
#[path = "../features/fib.rs"]
mod fib;
#[path = "../features/hello.rs"]
mod hello;
#[path = "../features/widgets.rs"]
mod widgets;

// the programs of `transient-core/examples`, as they are
#[allow(dead_code)]
#[path = "../../../transient-core/examples/durable.rs"]
mod purchase;
#[allow(dead_code)]
#[path = "../../../transient-core/examples/hello_web.rs"]
mod questions;
#[allow(dead_code)]
#[path = "../../../transient-core/examples/stream.rs"]
mod stream;

pub fn master() -> Cloud<()> {
    // in the server, from the console and from REST
    on_server(input_nodes())                       // `nodes`, `add <host> <port> <y|n>`: the cluster
        | on_server(stream::distrib_stream())      // `fire`: every node of the cluster streams "hello world" to this one
        | on_server(purchase::order())             // `go`: a purchase that survives `kill -9`
        | on_server(questions::app())              // REST: /start/u asks for a name and then for the surnames
        // in the page
        | hello::feature()                         // the browser calls the server and shows the answer
        | widgets::feature()                       // a person, radio buttons, check boxes, a select and a link
        | chat::feature()                          // a name and a message
        | area::feature()                          // the server measures a text
        | fib::feature()                           // the server sends the Fibonacci numbers, one per second
}
