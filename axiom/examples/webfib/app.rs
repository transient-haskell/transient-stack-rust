//! `webFib` of the README of Transient: a link in the browser; when it is clicked the server computes the Fibonacci numbers, one
//! per second, prints each one and sends it to the browser, which shows it. The program is the same in the browser and in the server.

use axiom::*;
use std::time::Duration;
use transient_core::*;

fn fibs(count: usize) -> Vec<i64> {
    std::iter::successors(Some((0, 1)), |&(a, b)| Some((b, a + b))).map(|(a, _)| a).take(count).collect()
}

pub fn web_fib() -> Cloud<()> {
    on_browser(cdo! {
        local(render(wlink("go".to_string(), h1("hello fibonacci numbers"))));
        let r = at_remote(cdo! {
            let r = local(threads(1, choose(fibs(10))));
            local_io(move || {
                println!("{r}");
                std::thread::sleep(Duration::from_secs(1));
            });
            cpure(r)
        });
        local(render(raw_html(h2(r))))
    })
}

/// Streams "hello world" from all the connected nodes when `fire` is entered in the console of the server (`distribStream`)
pub fn distrib_stream() -> Cloud<()> {
    cdo! {
        local(transient_core::option("fire", "fire"));
        let r = clustered(local(choose(vec!["hello world".to_string(); 10])));
        local_io(move || println!("{r}"))
    }
}

/// The program of the README of Transient: `inputNodes <|> webFib <|> distribStream`. The browser and the server run the same one, so
/// that the log that the browser writes is the path that the server follows; the parts that use the console are only for the server.
pub fn main_app() -> Cloud<()> {
    on_server(input_nodes()) | web_fib() | on_server(distrib_stream())
}
