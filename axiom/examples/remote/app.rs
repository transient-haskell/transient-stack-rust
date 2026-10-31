//! The program is the same in the server and in the browser (`Hello.hs`): the browser calls the server with `at_remote` and shows
//! the answer. The server runs it too: it follows what the browser did, from its log, and does its part.

use axiom::*;
use transient_core::*;

pub fn app() -> Cloud<()> {
    on_browser(cdo! {
        let r = at_remote(cdo! {
            local_io(|| println!("SERVER: request received"));
            local_io(|| "hello from the server".to_string())
        });
        local(render(raw_html(p(format!("BROWSER: {r}")))))
    })
}
