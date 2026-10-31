//! `Area2.hs`: a menu of links; the first one asks for a text and the server computes its length (`atRemote`). The program is the
//! same in the browser and in the server.

use axiom::*;
use transient_core::*;

#[path = "../features/area.rs"]
mod area;

pub fn app() -> Cloud<()> {
    cdo! {
        local(render(raw_html(h1("Demo") + br() + br())));
        let op = local(render(
            wlink("one".to_string(), b("link-one")).append_html(" ".to_elem()) | wlink("two".to_string(), b("link-two")),
        ));
        if op == "one" { area::feature() } else { cempty() }
    }
}
