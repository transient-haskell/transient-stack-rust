//! `webFib` of the README of Transient: a link in the browser; when it is clicked the server computes the Fibonacci numbers, one per
//! second, prints each one and sends it to the browser, which shows it.

use axiom::*;
use std::time::Duration;
use transient_core::*;

fn fibs(count: usize) -> Vec<i64> {
    std::iter::successors(Some((0, 1)), |&(a, b)| Some((b, a + b))).map(|(a, _)| a).take(count).collect()
}

pub fn feature() -> Cloud<()> {
    on_browser(region(flow(cdo! {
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
    })))
}
