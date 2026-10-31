//! `Area2.hs`: a menu of links; the first one asks for a text and the server computes its length (`atRemote`). The program is the
//! same in the browser and in the server.

use axiom::*;
use transient_core::*;

pub fn app() -> Cloud<()> {
    cdo! {
        local(render(raw_html(h1("Demo") + br() + br())));
        let op = local(render(
            wlink("one".to_string(), b("link-one")).append_html(" ".to_elem()) | wlink("two".to_string(), b("link-two")),
        ));
        if op == "one" { area_app() } else { cempty() }
    }
}

fn area_app() -> Cloud<()> {
    on_browser(cdo! {
        let c = local(render(
            html_before(h1("Area"), html_before(p("Return the frequencies"),
                text_area("").attr("placeholder", "enter the content").attr("rows", "4").attr("cols", "80").append_html(br())))
            .at_end_again(input_submit("send".to_string()).fire(BrowserEvent::OnClick).append_html(br())),
        ));
        let r = at_remote(cdo! {
            local_io({
                let c = c.clone();
                move || println!("{c:?}")
            });
            local_io({
                let c = c.clone();
                move || c.chars().count() as i64
            })
        });
        local(render(raw_html(p(format!("got: {c} {r}")))));
        cempty::<()>()
    })
}
