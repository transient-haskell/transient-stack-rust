//! `Hello.hs`: the browser calls the server and shows the answer. The server runs the same code: it follows what the browser did, from
//! its log, and does its part.

use axiom::*;
use transient_core::*;

pub fn feature() -> Cloud<()> {
    on_browser(region(flow(cdo! {
        let r = at_remote(cdo! {
            local_io(|| println!("SERVER: request received"));
            local_io(|| "hello from the server".to_string())
        });
        local(render(raw_html(p(format!("BROWSER: {r}")))))
    })))
}
