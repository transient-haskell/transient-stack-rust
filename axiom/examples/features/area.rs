//! `Area2.hs`: a text and a button; the server computes the length of the text.

use axiom::*;
use transient_core::*;

pub fn feature() -> Cloud<()> {
    on_browser(cdo! {
        let c = local(render(
            html_before(h1("Area"), html_before(p("Return the frequencies"),
                text_area("").attr("placeholder", "enter the content").attr("rows", "4").attr("cols", "80").append_html(br())))
            .at_end_again(input_submit("send".to_string()).fire(BrowserEvent::OnClick).append_html(br())),
        ));
        let r = at_remote(cdo! {
            [c]
            local(lift(move || println!("{c:?}")));
            local(lift(move || c.chars().count() as i64))
        });
        local(render(raw_html(p(format!("got: {c} {r}")))));
        cempty::<()>()
    })
}
